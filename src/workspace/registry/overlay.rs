//! How `-Zoverlay` queries, selects and reports downstream releases during resolution and
//! updates.

use cargo_util::collections::HashMap;

use crate::sources::IndexSummary;
use crate::sources::source::{QueryKind, Source};
use crate::util::errors::CargoResult;
use crate::util::interning::InternedString;
use crate::workspace::{Dependency, PackageId, SourceId};

use super::PackageRegistry;

/// How an update uses the previous lockfile when querying for downstream releases.
pub(super) enum OverlayUpdates {
    /// Use ordinary resolution, including downstream releases the source selects automatically.
    Normal,
    /// Keep locked downstream releases eligible alongside ordinary update candidates.
    Retain(PreviousVersions),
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
    /// For `cargo update` without `--overlay-only`, keep the locked downstream releases
    /// in `ids` eligible without locking them.
    pub(crate) fn retain_locked_overlay_versions(&mut self, ids: impl Iterator<Item = PackageId>) {
        self.overlay_updates = OverlayUpdates::Retain(PreviousVersions::new(ids));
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
