// SPDX-License-Identifier: MIT OR Apache-2.0
//! The estimate store: recent measured peak memory per compile unit.
//!
//! The store lives below the build's target directory in
//! `.cargo-memory/estimates.v1.json` and is written back atomically after a
//! unit ends. Any read or parse error yields an empty store.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::Context as _;
use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::util::CargoResult;

/// Sequence for unique temporary file names.
static TEMP_SEQUENCE: AtomicUsize = AtomicUsize::new(0);

/// How many recent peaks are kept per unit.
pub const MAX_RECENT: usize = 8;

/// Current store format version.
pub const STORE_VERSION: u32 = 1;

/// Directory below the target directory that holds the store.
pub const STORE_DIR: &str = ".cargo-memory";

/// File name of the store.
pub const STORE_FILE: &str = "estimates.v1.json";

/// Recent peak memory values per unit key.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EstimateStore {
    version: u32,
    units: BTreeMap<String, Vec<u64>>,
}

impl EstimateStore {
    /// Returns an empty store.
    pub fn new() -> EstimateStore {
        EstimateStore {
            version: STORE_VERSION,
            units: BTreeMap::new(),
        }
    }

    /// Returns the path of the store below `target_dir`.
    pub fn path(target_dir: &Path) -> PathBuf {
        target_dir.join(STORE_DIR).join(STORE_FILE)
    }

    /// Loads the store; a missing, unreadable or corrupt file is empty.
    ///
    /// A symlink or a non-regular file is never read. Unusable entries (an
    /// empty array, more than [`MAX_RECENT`] peaks or a zero peak) are dropped.
    pub fn load(path: &Path) -> EstimateStore {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return EstimateStore::new(),
            Err(err) => {
                warn!(
                    "cargo-memory: cannot inspect estimate store `{}`: {err}",
                    path.display()
                );
                return EstimateStore::new();
            }
        };
        if metadata.file_type().is_symlink() {
            warn!(
                "cargo-memory: estimate store `{}` is a symlink; ignoring it",
                path.display()
            );
            return EstimateStore::new();
        }
        if !metadata.is_file() {
            warn!(
                "cargo-memory: estimate store `{}` is not a regular file; ignoring it",
                path.display()
            );
            return EstimateStore::new();
        }
        let contents = match fs::read_to_string(path) {
            Ok(contents) => contents,
            Err(err) => {
                warn!(
                    "cargo-memory: cannot read estimate store `{}`: {err}",
                    path.display()
                );
                return EstimateStore::new();
            }
        };
        let mut store = match serde_json::from_str::<EstimateStore>(&contents) {
            Ok(store) if store.version == STORE_VERSION => store,
            _ => {
                warn!(
                    "cargo-memory: estimate store `{}` is corrupt or has an unsupported version; ignoring it",
                    path.display()
                );
                return EstimateStore::new();
            }
        };
        let before = store.units.len();
        store.units.retain(|key, peaks| {
            !key.is_empty()
                && !peaks.is_empty()
                && peaks.len() <= MAX_RECENT
                && peaks.iter().all(|peak| *peak > 0)
        });
        let dropped = before - store.units.len();
        if dropped != 0 {
            warn!(
                "cargo-memory: ignoring {dropped} unusable estimate entr{} in `{}`",
                if dropped == 1 { "y" } else { "ies" },
                path.display()
            );
        }
        store
    }

    /// Returns the estimate for `key`: the maximum recent peak, else `default`.
    pub fn estimate(&self, key: &str, default: u64) -> u64 {
        self.units
            .get(key)
            .and_then(|peaks| peaks.iter().copied().max())
            .unwrap_or(default)
    }

    /// Records a peak, keeping at most the [`MAX_RECENT`] most recent values.
    ///
    /// A zero peak is unusable and is ignored.
    pub fn record(&mut self, key: &str, peak: u64) {
        if peak == 0 {
            return;
        }
        let peaks = self.units.entry(key.to_string()).or_default();
        peaks.push(peak);
        if peaks.len() > MAX_RECENT {
            peaks.drain(..peaks.len() - MAX_RECENT);
        }
    }

    /// Writes the store atomically and durably.
    ///
    /// A private, uniquely named temporary file is written in the same
    /// directory, flushed and fsynced, renamed over the store, and the
    /// directory is fsynced. The temporary file is removed on any error.
    pub fn save(&self, path: &Path) -> CargoResult<()> {
        let dir = path.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(dir).with_context(|| format!("failed to create `{}`", dir.display()))?;
        let data = serde_json::to_vec(self).context("failed to serialize memory estimates")?;
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(STORE_FILE);
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temp = dir.join(format!("{name}.tmp.{}.{sequence}", process::id()));
        let result = write_and_replace(&temp, path, dir, &data);
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }
}

fn write_and_replace(temp: &Path, path: &Path, dir: &Path, data: &[u8]) -> CargoResult<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(temp)
        .with_context(|| format!("failed to create `{}`", temp.display()))?;
    file.write_all(data)
        .with_context(|| format!("failed to write `{}`", temp.display()))?;
    file.sync_all()
        .with_context(|| format!("failed to sync `{}`", temp.display()))?;
    drop(file);
    fs::rename(temp, path).with_context(|| format!("failed to replace `{}`", path.display()))?;
    File::open(dir)
        .and_then(|dir| dir.sync_all())
        .with_context(|| format!("failed to sync directory `{}`", dir.display()))?;
    Ok(())
}

impl Default for EstimateStore {
    fn default() -> EstimateStore {
        EstimateStore::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_files(path: &Path) -> Vec<PathBuf> {
        fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.contains(".tmp."))
            })
            .collect()
    }

    #[test]
    fn round_trips_through_the_store_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = EstimateStore::path(dir.path());
        let mut store = EstimateStore::new();
        store.record("foo@1.0.0::foo::lib::dev", 1234);
        store.save(&path).unwrap();

        let loaded = EstimateStore::load(&path);
        assert_eq!(loaded.estimate("foo@1.0.0::foo::lib::dev", 99), 1234);
        assert_eq!(loaded.estimate("unknown", 99), 99);
    }

    #[test]
    fn serializes_the_versioned_shape() {
        let mut store = EstimateStore::new();
        store.record("v1:serde@1.0.0::serde::lib::dev::build", 42);
        let json = serde_json::to_string(&store).unwrap();
        assert_eq!(
            json,
            r#"{"version":1,"units":{"v1:serde@1.0.0::serde::lib::dev::build":[42]}}"#
        );
        let loaded: EstimateStore = serde_json::from_str(&json).unwrap();
        assert_eq!(
            loaded.estimate("v1:serde@1.0.0::serde::lib::dev::build", 0),
            42
        );
    }

    #[test]
    fn estimate_is_the_maximum_of_the_recent_peaks() {
        let mut store = EstimateStore::new();
        store.record("k", 10);
        store.record("k", 30);
        store.record("k", 20);
        assert_eq!(store.estimate("k", 0), 30);
    }

    #[test]
    fn corrupt_store_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = EstimateStore::path(dir.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "not json").unwrap();
        let store = EstimateStore::load(&path);
        assert_eq!(store.estimate("k", 42), 42);
    }

    #[test]
    fn wrong_version_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = EstimateStore::path(dir.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"version":99,"units":{"k":[1]}}"#).unwrap();
        let store = EstimateStore::load(&path);
        assert_eq!(store.estimate("k", 42), 42);
    }

    #[test]
    fn keeps_only_the_eight_most_recent_peaks() {
        let mut store = EstimateStore::new();
        for peak in 0..10 {
            store.record("k", peak);
        }
        let peaks = &store.units["k"];
        assert_eq!(peaks.len(), MAX_RECENT);
        assert_eq!(peaks.first(), Some(&2));
        assert_eq!(peaks.last(), Some(&9));
    }

    #[test]
    fn save_is_atomic_and_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = EstimateStore::path(dir.path());
        let mut store = EstimateStore::new();
        store.record("k", 7);
        store.save(&path).unwrap();
        assert!(path.exists());
        assert!(temp_files(&path).is_empty());
    }

    #[test]
    fn failed_write_keeps_the_old_store_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = EstimateStore::path(dir.path());
        // A directory at the store path makes the final rename fail.
        fs::create_dir_all(&path).unwrap();
        let mut store = EstimateStore::new();
        store.record("k", 7);
        assert!(store.save(&path).is_err());
        assert!(path.is_dir());
        assert!(temp_files(&path).is_empty());
    }

    #[test]
    fn zero_or_oversized_entries_are_unusable() {
        let dir = tempfile::tempdir().unwrap();
        let path = EstimateStore::path(dir.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{"version":1,"units":{"zero":[0],"mixed":[100,0],"oversized":[1,2,3,4,5,6,7,8,9],"ok":[5]}}"#,
        )
        .unwrap();
        let store = EstimateStore::load(&path);
        assert_eq!(store.estimate("zero", 42), 42);
        assert_eq!(store.estimate("mixed", 42), 42);
        assert_eq!(store.estimate("oversized", 42), 42);
        assert_eq!(store.estimate("ok", 42), 5);
    }

    #[test]
    fn record_ignores_zero_peaks() {
        let mut store = EstimateStore::new();
        store.record("k", 0);
        assert_eq!(store.estimate("k", 42), 42);
        store.record("k", 5);
        assert_eq!(store.estimate("k", 42), 5);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_store_is_ignored() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let path = EstimateStore::path(dir.path());
        let target = dir.path().join("real-store.json");
        let mut real = EstimateStore::new();
        real.record("k", 99);
        real.save(&target).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        symlink(&target, &path).unwrap();

        let loaded = EstimateStore::load(&path);
        assert_eq!(loaded.estimate("k", 42), 42);
        assert!(
            fs::symlink_metadata(&path)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }
}
