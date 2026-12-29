//! How `-Zregistry-overlay` selects overlay versions from an overlay registry.

use crate::sources::IndexSummary;
use crate::sources::source::{QueryKind, Source};
use crate::util::{CargoResult, base_version};
use crate::workspace::Dependency;

use super::{Kind, PackageRegistry, query_with_context};

impl PackageRegistry<'_> {
    /// Query `primary` for `dep`, then add eligible overlay versions, if any.
    pub(super) async fn query_with_overlay(
        &self,
        primary: &dyn Source,
        dep: &Dependency,
        kind: QueryKind,
        f: &mut dyn FnMut(IndexSummary),
    ) -> CargoResult<()> {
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
            if self.is_eligible_overlay_version(dep, &entry) {
                f(entry);
            }
        }
        Ok(())
    }

    /// Whether `entry` from the overlay registry can satisfy `dep` in place of an upstream
    /// version.
    fn is_eligible_overlay_version(&self, dep: &Dependency, entry: &IndexSummary) -> bool {
        let IndexSummary::Candidate(summary) = entry else {
            return false;
        };
        if base_version(summary.version()).is_none() {
            return false;
        }
        let mode = self.gctx.version_req_match_mode();
        dep.matches_ignoring_source(summary.package_id(), mode)
    }
}
