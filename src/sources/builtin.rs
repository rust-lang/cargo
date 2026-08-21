use std::cell::RefCell;
use std::collections::hash_map::Entry;
use std::path::Path;

use semver::Version;

use crate::CargoResult;
use crate::sources::IndexSummary;
use crate::sources::source::MaybePackage;
use crate::sources::source::QueryKind;
use crate::sources::source::Source;
use crate::util::VersionReqMatchMode;
use crate::util::internal;
use crate::workspace::Dependency;
use crate::workspace::Manifest;
use crate::workspace::Package;
use crate::workspace::PackageId;
use crate::workspace::SourceId;
use cargo_util::collections::HashMap;

/// A builtin source represents standard library packages used in build-std, which are "built into"
/// the toolchain.
///
/// The packages it returns are synthetic and don't have any information from the real packages in
/// the standard library. They don't exist on the filesystem, have no Targets, and can't be used to
/// generate a Unit.
pub struct BuiltinSource {
    /// The unique identifier for this source
    source_id: SourceId,
    /// Cache of packages returned by this source
    packages: RefCell<HashMap<PackageId, Package>>,
}

impl<'gctx> BuiltinSource {
    pub fn new(source_id: SourceId) -> CargoResult<Self> {
        Ok(Self {
            source_id,
            packages: Default::default(),
        })
    }

    fn get_package(&self, pkg_id: PackageId) -> CargoResult<Package> {
        let mut packages = self.packages.borrow_mut();
        let pkg = match packages.entry(pkg_id) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(Package::new(
                Manifest::synthetic_builtin(pkg_id)?,
                Path::new(&format!("/rustc/library/{}/Cargo.toml", pkg_id.name())),
            )),
        };
        Ok(pkg.clone())
    }
}

#[async_trait::async_trait(?Send)]
impl Source for BuiltinSource {
    /// All builtin dependencies are opaque, so this will return a summary without any dependencies when queried
    async fn query(
        &self,
        dep: &Dependency,
        _kind: QueryKind,
        f: &mut dyn FnMut(IndexSummary),
    ) -> CargoResult<()> {
        if !dep.source_id().is_builtin() {
            return Ok(());
        }
        let id = PackageId::new(dep.package_name(), Version::new(0, 0, 0), dep.source_id());
        let pkg = self.get_package(id)?;
        let summary = pkg.summary();

        if dep.matches(summary, VersionReqMatchMode::Default) {
            f(IndexSummary::Candidate(summary.clone()))
        }
        Ok(())
    }

    fn supports_checksums(&self) -> bool {
        false
    }

    fn requires_precise(&self) -> bool {
        false
    }

    fn source_id(&self) -> SourceId {
        self.source_id
    }

    /// The Package returned does not exist on the filesystem, unlike other sources.
    async fn download(&self, id: PackageId) -> CargoResult<MaybePackage> {
        if !id.source_id().is_builtin() {
            return Err(internal(format!("failed to find {} in builtin source", id)));
        }
        Ok(MaybePackage::Ready(self.get_package(id)?))
    }

    async fn finish_download(&self, _id: PackageId, _data: Vec<u8>) -> CargoResult<Package> {
        panic!("no download should have started")
    }

    fn fingerprint(&self, _pkg: &Package) -> CargoResult<String> {
        Err(internal(format!("no fingerprint")))
    }

    fn describe(&self) -> String {
        self.source_id.to_string()
    }

    fn invalidate_cache(&self) {
        // No local cache
    }

    fn set_quiet(&mut self, _quiet: bool) {
        // Source does not display status
    }
}
