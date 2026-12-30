//! How `-Zregistry-overlay` selects overlay versions from an overlay registry.

use anyhow::bail;
use tracing::debug;

use cargo_util::collections::HashMap;

use crate::resolver::Resolve;
use crate::sources::IndexSummary;
use crate::sources::source::{QueryKind, Source};
use crate::util::{CargoResult, VersionExt, VersionReqMatchMode, base_version};
use crate::workspace::{Dependency, PackageId, SourceId};

use super::{Kind, PackageRegistry, query_with_context};

impl PackageRegistry<'_> {
    /// Resolve without the overlay registry, selecting only upstream versions.
    pub(crate) fn disable_overlay_registry(&mut self) {
        self.source_config.disable_overlay_registry();
    }

    /// Record the registry each overlay version in `resolved` was requested from, for
    /// `overlay-of` in `Cargo.lock`.
    pub(crate) fn record_overlay_versions(&self, resolved: &mut Resolve) {
        if !self.source_config.has_overlay() {
            return;
        }
        let mut overlay_versions = HashMap::default();
        for (id, deps) in resolved
            .iter()
            .flat_map(|pkg| resolved.deps_not_replaced(pkg))
        {
            for dep in deps {
                let primary = dep.source_id();
                if self.source_config.overlay_for(primary) != Some(id.source_id()) {
                    continue;
                }
                // A `[patch]` can name a package in the overlay registry directly.
                if self
                    .patches_available
                    .get(primary.canonical_url())
                    .is_some_and(|ids| ids.contains(&id))
                {
                    continue;
                }
                overlay_versions.insert(id, primary);
            }
        }
        resolved.set_overlay_versions(overlay_versions);
    }

    /// Register the overlay versions in `previous` that `keep` keeps.
    pub(crate) fn register_locked_overlay_versions(
        &mut self,
        previous: &Resolve,
        keep: &dyn Fn(&PackageId) -> bool,
    ) {
        for (&id, &primary) in previous.overlay_versions() {
            if keep(&id) {
                self.locked_overlay_versions
                    .entry((primary, id.name()))
                    .or_default()
                    .push(id);
            }
        }
    }

    /// Return the locked overlay versions that match `dep`, failing if `overlay-with` no longer
    /// serves them.
    fn locked_overlay_versions_for(&self, dep: &Dependency) -> CargoResult<Vec<PackageId>> {
        let Some(locked) = self
            .locked_overlay_versions
            .get(&(dep.source_id(), dep.package_name()))
        else {
            return Ok(Vec::new());
        };
        let locked: Vec<_> = locked
            .iter()
            .copied()
            // Always match prereleases, since we want diagnostics even without `-Zregistry-overlay`.
            .filter(|&id| dep.matches_ignoring_source(id, VersionReqMatchMode::Prerelease))
            .collect();
        let overlay = self.source_config.overlay_for(dep.source_id());
        if let Some(id) = locked.iter().find(|id| overlay != Some(id.source_id())) {
            let reason = match overlay {
                None => "is not enabled by `overlay-with`".to_owned(),
                Some(overlay) => format!(
                    "is not from the configured `overlay-with` registry (`{}`)",
                    overlay.display_registry_name()
                ),
            };
            bail!(
                "locked overlay version `{id}` {reason}\n\
                 note: `Cargo.lock` locks `{name}` from {} in place of {}\n\
                 help: to select a different version, run `cargo update {name}@{}`",
                id.source_id(),
                dep.source_id(),
                id.version(),
                name = id.name(),
            );
        }
        Ok(locked)
    }

    /// Query `primary` for `dep`, then add eligible overlay versions, if any.
    pub(super) async fn query_with_overlay(
        &self,
        primary: &dyn Source,
        dep: &Dependency,
        kind: QueryKind,
        f: &mut dyn FnMut(IndexSummary),
    ) -> CargoResult<()> {
        let locked = self.locked_overlay_versions_for(dep)?;
        query_with_context(primary, dep, kind, f).await?;

        // Locked dependencies keep their version, and `--precise` doesn't currently
        // support overlay versions.
        if kind != QueryKind::Exact
            || dep.is_locked()
            || primary
                .source_id()
                .precise_registry_version(&dep.package_name())
                .is_some()
        {
            return Ok(());
        }
        let Some(overlay) = self.source_config.overlay_for(dep.source_id()) else {
            return Ok(());
        };

        self.ensure_loaded(overlay, Kind::Normal)?;
        let source = self
            .sources
            .borrow()
            .get(overlay)
            .expect("loaded source not present")
            .clone();
        // The index only matches prereleases that a requirement names, so take every version
        // and match the requirement here.
        let query = Dependency::parse(dep.package_name(), None, overlay)?;
        let mut entries = Vec::new();
        query_with_context(&*source, &query, QueryKind::Exact, &mut |entry| {
            entries.push(entry)
        })
        .await?;
        for entry in entries {
            // A locked overlay version stays eligible, even after a collision or a yank.
            if locked.contains(&entry.package_id())
                || self
                    .is_eligible_overlay_version(dep, primary, &entry)
                    .await?
            {
                f(entry);
            }
        }
        Ok(())
    }

    /// Whether `entry` from the overlay registry can satisfy `dep` in place of an upstream
    /// version from `primary`.
    async fn is_eligible_overlay_version(
        &self,
        dep: &Dependency,
        primary: &dyn Source,
        entry: &IndexSummary,
    ) -> CargoResult<bool> {
        let IndexSummary::Candidate(summary) = entry else {
            return Ok(false);
        };
        let Some(base) = base_version(summary.version()) else {
            return Ok(false);
        };
        let mode = self.gctx.version_req_match_mode();
        if !dep.matches_ignoring_source(summary.package_id(), mode) {
            return Ok(false);
        }
        // The overlay registry only serves overlay versions of upstream crates, so dependencies
        // must come from the upstream registry.
        let outside = summary
            .dependencies()
            .iter()
            .find(|d| d.is_transitive() && !same_registry(d.source_id(), dep.source_id()));
        if let Some(outside) = outside {
            debug!(
                "overlay version depends on `{}` outside the upstream registry ({} {})",
                outside.package_name(),
                summary.name(),
                summary.version()
            );
            return Ok(false);
        }
        // Skip an overlay version that upstream also published, since tools that identify packages
        // by name and version couldn't tell them apart.
        if !query_upstream(primary, dep, summary.version())
            .await?
            .is_empty()
        {
            debug!(
                "overlay version collides with upstream ({} {})",
                summary.name(),
                summary.version()
            );
            return Ok(false);
        }
        // An overlay version can stand in for a yanked or unavailable base.
        let base_exists = query_upstream(primary, dep, &base)
            .await?
            .iter()
            .any(|entry| {
                matches!(
                    entry,
                    IndexSummary::Candidate(_)
                        | IndexSummary::Yanked(_)
                        | IndexSummary::Unavailable(_)
                )
            });
        if !base_exists {
            debug!(
                "overlay version has no upstream base {base} ({} {})",
                summary.name(),
                summary.version()
            );
        }
        Ok(base_exists)
    }
}

/// Query `primary` for `version` of `dep`, including yanked and unavailable entries.
async fn query_upstream(
    primary: &dyn Source,
    dep: &Dependency,
    version: &semver::Version,
) -> CargoResult<Vec<IndexSummary>> {
    let mut exact = dep.clone();
    exact.set_version_req(version.to_exact_req().into());
    let mut entries = Vec::new();
    query_with_context(primary, &exact, QueryKind::RejectedVersions, &mut |entry| {
        entries.push(entry)
    })
    .await?;
    Ok(entries)
}

/// crates.io has separate Git and sparse source IDs.
fn same_registry(a: SourceId, b: SourceId) -> bool {
    a == b || (a.is_crates_io() && b.is_crates_io())
}
