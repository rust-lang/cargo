//! Reclaim old compilation outputs without evicting the last successful build.

use std::collections::{BTreeMap, hash_map};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};

use cargo_util::collections::{HashMap, HashSet};
use cargo_util::paths;
use ignore::{WalkBuilder, WalkState};
use portable_atomic::AtomicU64;
use rusqlite::Connection;
use walkdir::WalkDir;

use super::{ParentId, Timestamp, UPDATE_RESOLUTION};
use crate::ops::CleanContext;
use crate::util::{FileLock, Filesystem, try_canonicalize};
use crate::{CargoResult, GlobalContext};

struct BuildDir {
    id: ParentId,
    /// `None` if no recorded build in this directory was successful.
    last_successful_build: Option<Timestamp>,
}

struct TrackedUnit {
    /// When a build last used this unit.
    timestamp: Timestamp,
    /// The row in the `build_unit` table.
    rowid: i64,
}

/// Deletes the least recently used units of each build directory until it fits
/// in `max_size`. Keeps units that the last successful build or a later build
/// used, even if the directory stays over the limit.
///
/// Skips `removed_dirs`, which an earlier cleanup already counted. They are
/// still on disk in a dry run.
pub(super) fn clean(
    conn: &Connection,
    ctx: &mut CleanContext<'_>,
    max_size: u64,
    removed_dirs: &[PathBuf],
) -> CargoResult<()> {
    let removed_dirs: HashSet<_> = removed_dirs.iter().map(PathBuf::as_path).collect();
    let dirs = build_dirs(conn, ctx.gctx, &removed_dirs)?;
    let units = inactive_units(conn, &dirs)?;
    clean_units(conn, ctx, max_size, &removed_dirs, &dirs, &units)
}

fn build_dirs(
    conn: &Connection,
    gctx: &GlobalContext,
    removed_dirs: &HashSet<&Path>,
) -> CargoResult<BTreeMap<PathBuf, BuildDir>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, path, last_successful_build FROM build_cache_dir
         WHERE EXISTS (SELECT 1 FROM build_unit WHERE dir_id = build_cache_dir.id)",
    )?;
    let mut rows = stmt.query([])?;
    let mut dirs = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let path = paths::bytes2path(row.get_ref(1)?.as_blob()?)?;
        let root = match try_canonicalize(&path) {
            Ok(root) => root,
            // A missing drive may be temporarily disconnected.
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                continue;
            }
            Err(e) => {
                crate::display_warning_with_error(
                    &format!("failed to inspect directory `{}`", path.display()),
                    &e.into(),
                    &mut gctx.shell(),
                );
                continue;
            }
        };
        // A symlink may have replaced the recorded root. Its target must
        // not inherit the original directory's build history.
        if root != path || root.ancestors().any(|path| removed_dirs.contains(path)) {
            continue;
        }
        dirs.insert(
            root,
            BuildDir {
                id: row.get(0)?,
                last_successful_build: row.get(2)?,
            },
        );
    }
    Ok(dirs)
}

/// Returns the units that were last used before the last successful build.
fn inactive_units(
    conn: &Connection,
    dirs: &BTreeMap<PathBuf, BuildDir>,
) -> CargoResult<BTreeMap<PathBuf, TrackedUnit>> {
    let mut stmt =
        conn.prepare_cached("SELECT rowid, path, timestamp FROM build_unit WHERE dir_id = ?1")?;
    let mut units = BTreeMap::new();
    for (root, dir) in dirs {
        // A unit used by the last successful build can have a timestamp up
        // to UPDATE_RESOLUTION older than that build. Count back from the
        // build, not from now, so the protection does not expire.
        let inactive_before = dir
            .last_successful_build
            .unwrap_or_default()
            .saturating_sub(UPDATE_RESOLUTION);
        let mut rows = stmt.query([dir.id])?;
        while let Some(row) = rows.next()? {
            let timestamp = row.get(2)?;
            if timestamp >= inactive_before {
                continue;
            }
            let path = root.join(paths::bytes2path(row.get_ref(1)?.as_blob()?)?);
            let rowid = row.get(0)?;
            units.insert(path, TrackedUnit { timestamp, rowid });
        }
    }
    Ok(units)
}

fn clean_units(
    conn: &Connection,
    ctx: &mut CleanContext<'_>,
    max_size: u64,
    removed_dirs: &HashSet<&Path>,
    dirs: &BTreeMap<PathBuf, BuildDir>,
    units: &BTreeMap<PathBuf, TrackedUnit>,
) -> CargoResult<()> {
    let mut last_cleaned_root: Option<&Path> = None;
    for (root, dir) in dirs {
        // Without a successful build, GC keeps all of the directory's own units.
        // Don't delete the units of a nested build directory in their place.
        if dir.last_successful_build.is_none() {
            continue;
        }
        // Skip nested build directories, e.g. target/rust-analyzer. The outer one
        // includes their units, so now either both fit or GC can't delete more.
        // Path order puts them right after the outer one, so check only the last root.
        if last_cleaned_root.is_some_and(|last| root.starts_with(last)) {
            continue;
        }
        let mut candidates: Vec<_> = units
            .range::<PathBuf, _>(root..)
            .take_while(|(path, _)| path.starts_with(root))
            .map(|(path, unit)| (path.as_path(), unit))
            .collect();
        if candidates.is_empty() {
            continue;
        }
        let dir_size = match measure_build_dir(root, units, removed_dirs) {
            Ok(size) => size,
            Err(e) => {
                crate::display_warning_with_error(
                    &format!(
                        "failed to get the size of build directory `{}`",
                        root.display()
                    ),
                    &e,
                    &mut ctx.gctx.shell(),
                );
                continue;
            }
        };
        last_cleaned_root = Some(root);
        // Units used by the same build often tie. The sort is stable and keeps
        // them in path order, so a dry run and a real run select the same units.
        candidates.sort_by_key(|(_, unit)| unit.timestamp);
        clean_dir(conn, ctx, max_size, candidates, dir_size, removed_dirs)?;
    }
    Ok(())
}

struct BuildDirSize<'a> {
    total_bytes: u64,
    /// The size in bytes of each unit that is on disk.
    units: HashMap<&'a Path, u64>,
}

/// Returns the size of all regular files in `root`, and of each unit in `units`
/// that is still on disk.
fn measure_build_dir<'a>(
    root: &Path,
    units: &'a BTreeMap<PathBuf, TrackedUnit>,
    removed_dirs: &HashSet<&Path>,
) -> CargoResult<BuildDirSize<'a>> {
    let total = AtomicU64::new(0);
    let sizes = Mutex::new(HashMap::default());
    let visit = |entry: Result<ignore::DirEntry, _>| -> CargoResult<WalkState> {
        let entry = entry?;
        let meta = entry.metadata()?;
        if meta.is_file() {
            total.fetch_add(meta.len(), Ordering::Relaxed);
        } else if meta.is_dir() {
            // A dry run still sees directories selected by --max-build-age.
            if removed_dirs.contains(entry.path()) {
                return Ok(WalkState::Skip);
            }
            if let Some((path, _)) = units.get_key_value(entry.path()) {
                // One worker owns the entire unit, including any nested builds.
                // Skip its subtree in the parallel walk so nothing counts twice.
                let size = measure_unit(path, removed_dirs)?;
                total.fetch_add(size, Ordering::Relaxed);
                sizes.lock().unwrap().insert(path.as_path(), size);
                return Ok(WalkState::Skip);
            }
        }
        Ok(WalkState::Continue)
    };

    let error = OnceLock::new();
    let walker = WalkBuilder::new(root)
        .standard_filters(false)
        .follow_links(false)
        .build_parallel();
    walker.run(|| {
        Box::new(|entry| match visit(entry) {
            Ok(state) => state,
            Err(e) => {
                let _ = error.set(e);
                WalkState::Quit
            }
        })
    });
    if let Some(e) = error.into_inner() {
        return Err(e);
    }
    Ok(BuildDirSize {
        total_bytes: total.into_inner(),
        units: sizes.into_inner().unwrap(),
    })
}

fn measure_unit(path: &Path, removed_dirs: &HashSet<&Path>) -> CargoResult<u64> {
    let mut size = 0;
    let entries = WalkDir::new(path)
        .into_iter()
        .filter_entry(|e| !e.file_type().is_dir() || !removed_dirs.contains(e.path()));
    for entry in entries {
        let entry = entry?;
        if entry.file_type().is_file() {
            size += entry.metadata()?.len();
        }
    }
    Ok(size)
}

/// Deletes `candidates` in order until the build directory fits in `max_size`.
///
/// Also deletes the records of candidates that are no longer on disk.
fn clean_dir(
    conn: &Connection,
    ctx: &mut CleanContext<'_>,
    max_size: u64,
    candidates: Vec<(&Path, &TrackedUnit)>,
    dir_size: BuildDirSize<'_>,
    removed_dirs: &HashSet<&Path>,
) -> CargoResult<()> {
    let mut remaining = dir_size.total_bytes;
    let mut locks = HashMap::default();
    let mut delete_paths = Vec::new();
    let mut delete_rowids = Vec::new();
    for (path, unit) in candidates {
        let Some(size) = dir_size.units.get(path) else {
            // The walk didn't find the unit, e.g. after `rm -rf target/debug`, so
            // only delete its record.
            delete_rowids.push(unit.rowid);
            continue;
        };
        // The directory fits, so keep this unit. Don't stop here, because later
        // candidates can be missing units with stale records.
        if remaining <= max_size {
            continue;
        }
        let profile = path.ancestors().nth(3).unwrap();
        let lock = match locks.entry(profile) {
            hash_map::Entry::Occupied(e) => e.into_mut(),
            hash_map::Entry::Vacant(e) => e.insert(lock_profile(ctx.gctx, profile)?),
        };
        if lock.is_none() {
            continue;
        }
        remaining -= size;
        delete_paths.push(path.to_owned());
        delete_rowids.push(unit.rowid);
    }

    ctx.remove_paths_except(&delete_paths, removed_dirs)?;
    if ctx.dry_run {
        return Ok(());
    }
    let mut delete = conn.prepare_cached("DELETE FROM build_unit WHERE rowid = ?1")?;
    for rowid in delete_rowids {
        delete.execute([rowid])?;
    }
    for path in &delete_paths {
        // This fails if the package directory still contains other units.
        let _ = std::fs::remove_dir(path.parent().unwrap());
    }
    Ok(())
}

/// Locks a profile directory without waiting, or returns `None` if a build may
/// be using it.
///
/// GC already holds the package cache lock, but it only blocks builds with the
/// same CARGO_HOME. Builds also take this lock in `Layout::new`.
fn lock_profile(gctx: &GlobalContext, profile: &Path) -> CargoResult<Option<FileLock>> {
    if !profile.join(".cargo-build-lock").exists() {
        gctx.shell().note(format!(
            "skipping build units in `{}` because it has no `.cargo-build-lock` file",
            profile.display()
        ))?;
        return Ok(None);
    }
    match Filesystem::new(profile.to_owned()).try_open_rw_exclusive_create(".cargo-build-lock") {
        Ok(Some(lock)) => return Ok(Some(lock)),
        Ok(None) => gctx.shell().note(format!(
            "skipping build units in `{}` because a build is using it",
            profile.display()
        ))?,
        Err(e) => crate::display_warning_with_error(
            &format!("failed to lock build directory `{}`", profile.display()),
            &e,
            &mut gctx.shell(),
        ),
    }
    Ok(None)
}
