//! Reclaim objects in the shared storage that no build unit uses.

use std::path::PathBuf;

use cargo_util::collections::HashSet;
use walkdir::WalkDir;

use crate::CargoResult;
use crate::compiler::layout::SharedStorageLayout;
use crate::compiler::shared_storage::read_unit_objects;
use crate::ops::CleanContext;

/// Deletes the objects in `storage` that no unit in `out_dirs` uses.
///
/// The caller must hold the package cache lock. It keeps builds from adding
/// objects after this function reads the object lists.
pub(super) fn clean(
    ctx: &mut CleanContext<'_>,
    storage: &SharedStorageLayout,
    out_dirs: &[PathBuf],
) -> CargoResult<()> {
    let used: HashSet<_> = out_dirs
        .iter()
        .flat_map(|out_dir| read_unit_objects(out_dir))
        .map(|hash| storage.object(&hash.to_hex()))
        .collect();

    let mut unused = Vec::new();
    for entry in WalkDir::new(&storage.objects).min_depth(2).max_depth(2) {
        let path = entry?.into_path();
        if !used.contains(&path) {
            unused.push(path);
        }
    }
    ctx.remove_paths(&unused)
}
