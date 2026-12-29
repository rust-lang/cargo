//! How `-Zoverlay` queries, selects and reports downstream releases during resolution and
//! updates.

use cargo_util::collections::{HashMap, HashSet};

use crate::context::OverlayMode;
use crate::sources::IndexSummary;
use crate::sources::source::{QueryKind, Source};
use crate::util::errors::CargoResult;
use crate::util::interning::InternedString;
use crate::util::{OptVersionReq, VersionReqMatchMode, is_overlay_update, is_overlay_version};
use crate::workspace::{Dependency, PackageId, SourceId};

use super::PackageRegistry;

/// How an update uses the previous lockfile when querying for downstream releases.
pub(super) enum OverlayUpdates {
    /// Use ordinary resolution, including downstream releases the source selects automatically.
    Normal,
    /// Keep locked downstream releases eligible alongside ordinary update candidates.
    Retain(PreviousVersions),
    /// When a locked version matches, allow only it and newer downstream releases of its
    /// upstream version.
    OverlayOnly(PreviousVersions),
}

/// Versions from the previous lockfile, grouped by source and name.
pub(super) struct PreviousVersions(HashMap<(SourceId, InternedString), Vec<PackageId>>);

impl PreviousVersions {
    fn new(ids: impl Iterator<Item = PackageId>) -> Self {
        let mut versions = HashMap::default();
        for id in ids {
            versions
                .entry((id.source_id(), id.name()))
                .or_insert_with(Vec::new)
                .push(id);
        }
        Self(versions)
    }

    /// Return previous versions only for exact queries on unlocked dependencies.
    pub(super) fn for_query(&self, dep: &Dependency, kind: QueryKind) -> Option<&[PackageId]> {
        if kind != QueryKind::Exact || dep.is_locked() {
            return None;
        }
        self.0
            .get(&(dep.source_id(), dep.package_name()))
            .map(Vec::as_slice)
    }
}

impl<'gctx> PackageRegistry<'gctx> {
    /// For `cargo update --overlay-only`, limit each package in `ids` to its locked
    /// version and newer downstream releases of the same upstream version.
    pub(crate) fn restrict_to_overlay_updates(&mut self, ids: impl Iterator<Item = PackageId>) {
        self.overlay_updates = OverlayUpdates::OverlayOnly(PreviousVersions::new(ids));
    }

    /// For `cargo update` without `--overlay-only`, keep the locked downstream releases
    /// in `ids` eligible without locking them.
    pub(crate) fn retain_locked_overlay_versions(&mut self, ids: impl Iterator<Item = PackageId>) {
        self.overlay_updates = OverlayUpdates::Retain(PreviousVersions::new(ids));
    }

    /// Identify releases selected automatically or by `--overlay-only`.
    pub(crate) fn is_selected_overlay_version(&self, id: PackageId) -> CargoResult<bool> {
        if !self
            .gctx
            .cli_unstable()
            .overlay
            .is_some_and(|overlay| overlay.convention)
            || !is_overlay_version(id.version())
            || !id.source_id().is_registry()
        {
            return Ok(false);
        }
        if matches!(self.overlay_updates, OverlayUpdates::OverlayOnly(_)) {
            return Ok(true);
        }
        let sources = self.sources.borrow();
        let Some(source) = sources.get(id.source_id()) else {
            return Ok(false);
        };
        let mode = self
            .source_config
            .overlay_mode(source.replaced_source_id())?;
        Ok(mode == OverlayMode::Auto)
    }

    /// Collect downstream releases from the alternatives already
    /// queried for the lockfile report.
    pub(crate) fn available_overlay_versions(
        &self,
        id: PackageId,
        alternatives: &mut Vec<IndexSummary>,
    ) -> CargoResult<Option<(PackageId, Vec<PackageId>)>> {
        if !self
            .gctx
            .cli_unstable()
            .overlay
            .is_some_and(|overlay| overlay.convention)
            || matches!(self.overlay_updates, OverlayUpdates::OverlayOnly(_))
        {
            return Ok(None);
        }

        let is_update = |entry: &IndexSummary| is_newer_overlay_version(id, entry);
        if !alternatives.iter().any(is_update) {
            return Ok(None);
        }
        let sources = self.sources.borrow();
        let Some(source) = sources.get(id.source_id()) else {
            return Ok(None);
        };
        let mode = self
            .source_config
            .overlay_mode(source.replaced_source_id())?;
        if mode != OverlayMode::Manual {
            return Ok(None);
        }

        // Report downstream releases separately so they don't also count as "behind latest".
        let candidates = alternatives
            .extract_if(.., |entry| is_update(entry))
            .map(|entry| entry.package_id())
            .collect();
        Ok(Some((id, candidates)))
    }

    /// For `cargo update --overlay-only`, collect the newer downstream releases of a
    /// targeted package that resolution didn't select.
    pub(crate) fn skipped_overlay_versions(
        &self,
        id: PackageId,
        alternatives: &mut Vec<IndexSummary>,
    ) -> Option<(PackageId, Vec<PackageId>)> {
        let OverlayUpdates::OverlayOnly(targets) = &self.overlay_updates else {
            return None;
        };
        if !targets.0.contains_key(&(id.source_id(), id.name())) {
            return None;
        }
        // Report skipped releases separately so they don't also count as "behind latest".
        let skipped: Vec<_> = alternatives
            .extract_if(.., |entry| is_newer_overlay_version(id, entry))
            .map(|entry| entry.package_id())
            .collect();
        (!skipped.is_empty()).then_some((id, skipped))
    }

    /// Query for locked versions and newer downstream releases of their upstream versions.
    pub(super) async fn query_overlay_updates(
        source: &dyn Source,
        dep: &Dependency,
        previous: &[PackageId],
        f: &mut dyn FnMut(IndexSummary),
    ) -> CargoResult<()> {
        let mode = VersionReqMatchMode::Overlay;
        // Resolve normally if a downstream release requires a version absent from the lockfile.
        if !previous.iter().any(|&locked| dep.matches_id(locked, mode)) {
            return Self::query_with_context(source, dep, QueryKind::Exact, f).await;
        }

        // Query each range separately so the index can skip parsing unrelated versions.
        let mut query = dep.clone();
        let mut seen = HashSet::default();
        for locked in previous {
            query.set_version_req(OptVersionReq::overlay_candidates(locked.version()));
            Self::query_with_context(source, &query, QueryKind::Exact, &mut |summary| {
                let id = summary.package_id();
                if !dep.matches_id(id, mode) || !is_overlay_update(id.version(), locked.version()) {
                    return;
                }
                // Skip candidates already returned by another range.
                if previous.len() > 1 && !seen.insert(id) {
                    return;
                }
                f(summary);
            })
            .await?;
        }
        Ok(())
    }

    /// Include compatible locked downstream releases omitted by the ordinary dependency query.
    pub(super) async fn query_with_locked_overlay_versions(
        &self,
        source: &dyn Source,
        dep: &Dependency,
        locked_versions: &[PackageId],
        f: &mut dyn FnMut(IndexSummary),
    ) -> CargoResult<()> {
        // Avoid querying downstream releases already returned by the source.
        let mut missing = locked_versions.to_vec();
        Self::query_with_context(source, dep, QueryKind::Exact, &mut |summary| {
            missing.retain(|id| *id != summary.package_id());
            f(summary);
        })
        .await?;

        let mode = self.gctx.version_req_match_mode();
        for id in missing {
            if !dep.matches_id(id, mode) {
                continue;
            }

            let mut exact = dep.clone();
            exact.lock_to(id, mode);
            Self::query_with_context(source, &exact, QueryKind::Exact, f).await?;
        }
        Ok(())
    }
}

/// Whether `entry` is a newer downstream release of the same upstream version as `id`.
fn is_newer_overlay_version(id: PackageId, entry: &IndexSummary) -> bool {
    let candidate = entry.package_id();
    matches!(entry, IndexSummary::Candidate(_))
        && candidate.source_id() == id.source_id()
        && candidate.version() != id.version()
        && is_overlay_update(candidate.version(), id.version())
}
