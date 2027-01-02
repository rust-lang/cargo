// SPDX-License-Identifier: MIT OR Apache-2.0
//! Cgroup v2 and `/proc` readers for the memory ceiling and live signals.
//!
//! The ceiling is the run's own cgroup v2 `memory.max`. The cgroup path from
//! `/proc/self/cgroup` is resolved against the cgroup2 mount that contains it
//! in `/proc/self/mountinfo`, so a container that mounts only a delegated
//! subtree at `/sys/fs/cgroup` (the PERF-127a merge container) reads its own
//! job cgroup rather than a path that does not exist. A cgroup whose files
//! cannot be resolved is a typed refusal, not a silent fallback; physical RAM
//! is used only when the own cgroup genuinely has no limit (`memory.max` is
//! the literal `max`). The live signals are `memory.current` and the
//! `full avg10` line of `memory.pressure` (pressure stall information). On
//! other platforms the readers are inert so the gate stays inactive.

#[cfg(target_os = "linux")]
use std::fs;
use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
use anyhow::Context as _;
use anyhow::anyhow;
#[cfg(target_os = "linux")]
use tracing::debug;

use crate::util::CargoResult;

/// Default cgroup v2 mount point (`/sys/fs/cgroup`), the conventional host mount.
pub const CGROUP_MOUNT: &str = "/sys/fs/cgroup";

/// Parses `/proc/self/cgroup` and returns the unified (v2) path, if present.
///
/// A cgroup v2 entry looks like `0::/user.slice/session.scope`; a non-empty
/// controller list marks a cgroup v1 entry and is ignored.
pub fn parse_cgroup_path(contents: &str) -> Option<String> {
    contents.lines().find_map(|line| {
        let mut fields = line.splitn(3, ':');
        let hierarchy = fields.next()?;
        let controllers = fields.next()?;
        let path = fields.next()?;
        (hierarchy == "0" && controllers.is_empty()).then(|| path.to_string())
    })
}

/// Joins a cgroup v2 path with a cgroup mount point.
///
/// This is the correct join only when `mount` is the hierarchy root
/// (`/sys/fs/cgroup` on a host); containers that mount a subtree must use
/// [`resolve_cgroup_dir`], which subtracts the mount root first.
pub fn join_mount(path: &str, mount: &Path) -> PathBuf {
    mount.join(path.trim_start_matches('/'))
}

/// One cgroup2 mount from `/proc/self/mountinfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CgroupMount {
    /// Mount root inside the cgroup hierarchy (field 4 of mountinfo).
    root: String,
    /// Mount point in this process's mount namespace (field 5 of mountinfo).
    point: PathBuf,
}

/// Returns true when `path` is `prefix` itself or a path-boundary descendant
/// of it. `/a/b` is a prefix of `/a/b/c` but not of `/a/bc`.
fn has_path_prefix(path: &str, prefix: &str) -> bool {
    if prefix == "/" {
        return path.starts_with('/');
    }
    path == prefix || (path.starts_with(prefix) && path.as_bytes().get(prefix.len()) == Some(&b'/'))
}

/// Picks the cgroup2 mount whose root contains `cgroup`.
///
/// `/proc/self/mountinfo` fields 4 and 5 are the mount root and the mount
/// point. Nested cgroup2 mounts are possible, so the longest matching root
/// wins; lines that are not cgroup2 or are malformed are ignored.
fn cgroup2_mount(mountinfo: &str, cgroup: &str) -> Option<CgroupMount> {
    let mut best: Option<CgroupMount> = None;
    for line in mountinfo.lines() {
        let Some((pre, post)) = line.split_once(" - ") else {
            continue;
        };
        let fields: Vec<&str> = pre.split_whitespace().collect();
        let Some(fstype) = post.split_whitespace().next() else {
            continue;
        };
        if fstype != "cgroup2" {
            continue;
        }
        let (Some(root), Some(point)) = (fields.get(3), fields.get(4)) else {
            continue;
        };
        if !has_path_prefix(cgroup, root) {
            continue;
        }
        if best
            .as_ref()
            .map_or(true, |mount| root.len() > mount.root.len())
        {
            best = Some(CgroupMount {
                root: (*root).to_string(),
                point: PathBuf::from(*point),
            });
        }
    }
    best
}

/// Resolves the directory holding this process's cgroup files.
///
/// `cgroup` is the unified path from `/proc/self/cgroup`; `mountinfo` is the
/// text of `/proc/self/mountinfo`. The mount root is subtracted from `cgroup`
/// before the mount point is prepended, so a container that mounts only a
/// delegated subtree at `/sys/fs/cgroup` resolves `P/job-N` to
/// `/sys/fs/cgroup/job-N`. A path that no cgroup2 mount contains is a typed
/// `cgroup_mount_unresolved` refusal.
pub fn resolve_cgroup_dir(mountinfo: &str, cgroup: &str) -> CargoResult<PathBuf> {
    let mount = cgroup2_mount(mountinfo, cgroup).ok_or_else(|| {
        anyhow!(
            "cargo-memory: cgroup_mount_unresolved: no cgroup2 mount in /proc/self/mountinfo contains `{cgroup}`"
        )
    })?;
    let relative = cgroup
        .strip_prefix(mount.root.as_str())
        .filter(|relative| {
            mount.root == "/" || relative.is_empty() || relative.starts_with('/')
        })
        .ok_or_else(|| {
            anyhow!(
                "cargo-memory: cgroup_mount_unresolved: `{cgroup}` is not under the cgroup2 mount root `{}`",
                mount.root
            )
        })?;
    Ok(mount.point.join(relative.trim_start_matches('/')))
}

/// Parses `memory.max`; `None` means the literal `max` (no hard limit).
pub fn parse_memory_max(contents: &str) -> Option<u64> {
    let contents = contents.trim();
    if contents == "max" {
        return None;
    }
    contents.parse().ok()
}

/// Applies the ceiling fallback used by the tests and by callers that already
/// hold the two inputs: `max` or a missing limit means physical RAM.
pub fn resolve_ceiling(memory_max: Option<&str>, mem_total: Option<u64>) -> u64 {
    // No cgroup limit and no readable MemTotal means no limit at all.
    memory_max
        .and_then(parse_memory_max)
        .or(mem_total)
        .unwrap_or(u64::MAX)
}

/// Parses the `MemTotal:` line of `/proc/meminfo`, in bytes.
pub fn parse_mem_total(contents: &str) -> Option<u64> {
    contents.lines().find_map(|line| {
        let rest = line.strip_prefix("MemTotal:")?;
        let kb = rest.split_whitespace().next()?.parse::<u64>().ok()?;
        Some(kb.saturating_mul(1024))
    })
}

/// Parses `memory.current` (bytes used in the cgroup).
pub fn parse_memory_current(contents: &str) -> Option<u64> {
    contents.trim().parse().ok()
}

/// Parses `full avg10` from `memory.pressure`, in percentage points.
pub fn parse_pressure_full_avg10(contents: &str) -> Option<f64> {
    contents
        .lines()
        .find(|line| line.starts_with("full "))
        .and_then(|line| {
            line.split_whitespace()
                .find_map(|field| field.strip_prefix("avg10="))
        })
        .and_then(|value| value.parse().ok())
}

/// Reads `/proc/meminfo` `MemTotal` in bytes, or refuses.
#[cfg(target_os = "linux")]
fn mem_total() -> CargoResult<u64> {
    let contents = fs::read_to_string("/proc/meminfo")
        .context("cargo-memory: meminfo_unreadable: cannot read /proc/meminfo")?;
    parse_mem_total(&contents).ok_or_else(|| {
        anyhow!("cargo-memory: meminfo_unreadable: /proc/meminfo has no MemTotal line")
    })
}

/// Resolves the process's own cgroup v2 directory.
///
/// `Ok(None)` means the process is not on a cgroup v2 hierarchy (no `0::`
/// line, for example a cgroup v1 host); that is not a resolution failure, it
/// means there is no v2 limit to read. A v2 path that no cgroup2 mount can
/// resolve is an error.
#[cfg(target_os = "linux")]
fn v2_dir() -> CargoResult<Option<PathBuf>> {
    let contents = fs::read_to_string("/proc/self/cgroup")
        .context("cargo-memory: cgroup_unreadable: cannot read /proc/self/cgroup")?;
    let Some(cgroup) = parse_cgroup_path(&contents) else {
        return Ok(None);
    };
    let mountinfo = fs::read_to_string("/proc/self/mountinfo")
        .context("cargo-memory: mountinfo_unreadable: cannot read /proc/self/mountinfo")?;
    resolve_cgroup_dir(&mountinfo, &cgroup).map(Some)
}

/// Returns the hard ceiling in bytes: the own cgroup's `memory.max`, or
/// physical RAM when that limit is the literal `max`.
///
/// An unresolved cgroup path, an unreadable `memory.max` or a malformed
/// `memory.max` is a typed refusal; it is never silently replaced by
/// `MemTotal`. The resolved directory is logged at debug level.
#[cfg(target_os = "linux")]
pub fn ceiling() -> CargoResult<u64> {
    let Some(dir) = v2_dir()? else {
        return mem_total();
    };
    let path = dir.join("memory.max");
    let contents = fs::read_to_string(&path).with_context(|| {
        format!(
            "cargo-memory: cgroup_memory_max_unreadable: cannot read {}",
            path.display()
        )
    })?;
    let text = contents.trim();
    debug!(cgroup = %dir.display(), memory_max = %text, "memory cgroup ceiling");
    if text == "max" {
        return mem_total();
    }
    text.parse::<u64>().map_err(|_| {
        anyhow!(
            "cargo-memory: cgroup_memory_max_malformed: {} contains `{text}`",
            path.display()
        )
    })
}

/// Returns the memory used in the cgroup, in bytes.
///
/// The ceiling has already resolved the directory at gate construction; this
/// live signal is optional and returns `None` when the file is absent or the
/// directory can no longer be resolved (logged at debug level).
#[cfg(target_os = "linux")]
pub fn current() -> Option<u64> {
    let dir = live_dir()?;
    let contents = fs::read_to_string(dir.join("memory.current")).ok()?;
    parse_memory_current(&contents)
}

/// Returns the cgroup's `full avg10` memory pressure, in percentage points.
///
/// Optional like [`current`]: a missing PSI file does not fail the build.
#[cfg(target_os = "linux")]
pub fn pressure_full_avg10() -> Option<f64> {
    let dir = live_dir()?;
    let contents = fs::read_to_string(dir.join("memory.pressure")).ok()?;
    parse_pressure_full_avg10(&contents)
}

/// The resolved directory for the optional live signals; logs a resolution
/// failure once per call and returns `None`.
#[cfg(target_os = "linux")]
fn live_dir() -> Option<PathBuf> {
    match v2_dir() {
        Ok(dir) => dir,
        Err(err) => {
            debug!("memory cgroup live signal unavailable: {err:#}");
            None
        }
    }
}

/// Returns the hard ceiling in bytes; non-Linux builds have no cgroup reader.
#[cfg(not(target_os = "linux"))]
pub fn ceiling() -> CargoResult<u64> {
    Ok(0)
}

/// Returns the memory used in the cgroup; unavailable on non-Linux hosts.
#[cfg(not(target_os = "linux"))]
pub fn current() -> Option<u64> {
    None
}

/// Returns the memory pressure; unavailable on non-Linux hosts.
#[cfg(not(target_os = "linux"))]
pub fn pressure_full_avg10() -> Option<f64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_unified_cgroup_path() {
        let contents = "12:pids:/user.slice\n0::/user.slice/user-1000.slice/session.scope\n1:name=systemd:/x\n";
        assert_eq!(
            parse_cgroup_path(contents).as_deref(),
            Some("/user.slice/user-1000.slice/session.scope")
        );
    }

    #[test]
    fn ignores_cgroup_v1_entries() {
        let contents = "4:memory:/docker/abc\n1:name=systemd:/docker/abc\n";
        assert_eq!(parse_cgroup_path(contents), None);
        assert_eq!(parse_cgroup_path(""), None);
    }

    #[test]
    fn joins_the_mount_point() {
        assert_eq!(
            join_mount("/a/b", Path::new("/sys/fs/cgroup")),
            Path::new("/sys/fs/cgroup/a/b")
        );
        assert_eq!(
            join_mount("/", Path::new("/sys/fs/cgroup")),
            Path::new("/sys/fs/cgroup")
        );
    }

    #[test]
    fn memory_max_parses_a_limit() {
        assert_eq!(parse_memory_max("1073741824\n"), Some(1073741824));
        assert_eq!(parse_memory_max("max\n"), None);
        assert_eq!(parse_memory_max("nonsense"), None);
    }

    #[test]
    fn ceiling_falls_back_to_physical_ram() {
        assert_eq!(
            resolve_ceiling(Some("max"), Some(48 * 1024 * 1024 * 1024)),
            48 * 1024 * 1024 * 1024
        );
        assert_eq!(
            resolve_ceiling(None, Some(16 * 1024 * 1024 * 1024)),
            16 * 1024 * 1024 * 1024
        );
        assert_eq!(
            resolve_ceiling(Some("1073741824"), Some(48 * 1024 * 1024 * 1024)),
            1073741824
        );
        assert_eq!(resolve_ceiling(Some("max"), None), u64::MAX);
        assert_eq!(resolve_ceiling(None, None), u64::MAX);
        assert_eq!(resolve_ceiling(Some("nonsense"), None), u64::MAX);
    }

    #[test]
    fn parses_mem_total_in_bytes() {
        let contents = "MemTotal:       16384000 kB\nMemFree:  100 kB\n";
        assert_eq!(parse_mem_total(contents), Some(16384000 * 1024));
        assert_eq!(parse_mem_total("MemFree: 1 kB\n"), None);
    }

    #[test]
    fn parses_memory_current() {
        assert_eq!(parse_memory_current("123456\n"), Some(123456));
        assert_eq!(parse_memory_current("max"), None);
    }

    #[test]
    fn parses_full_pressure_avg10() {
        let contents = "some avg10=0.25 avg60=0.10 avg300=0.00 total=1234\nfull avg10=1.50 avg60=0.25 avg300=0.00 total=99\n";
        assert_eq!(parse_pressure_full_avg10(contents), Some(1.5));
        assert_eq!(parse_pressure_full_avg10("some avg10=9.00\n"), None);
        assert_eq!(
            parse_pressure_full_avg10("full avg10=0.00 avg60=0.00 avg300=0.00 total=0\n"),
            Some(0.0)
        );
    }

    const HOST_MOUNTINFO: &str = "36 35 0:32 / /sys/fs/cgroup rw,nosuid,nodev,noexec,relatime - cgroup2 cgroup2 rw,nsdelegate,memory_recursiveprot\n";

    // The 127a merge container: only the delegated scope P is mounted at
    // /sys/fs/cgroup, while --cgroupns=host keeps /proc/self/cgroup
    // host-absolute. The mount root is P, so P/job-N must resolve to
    // /sys/fs/cgroup/job-N.
    const CONTAINER_MOUNTINFO: &str = "36 35 0:32 /user.slice/user-1000.slice/user@1000.service/app.slice/run-p1.scope /sys/fs/cgroup rw,nosuid,nodev,noexec,relatime - cgroup2 cgroup2 rw,nsdelegate,memory_recursiveprot\n";

    #[test]
    fn resolves_the_host_native_p_job_cgroup() {
        let cgroup =
            "/user.slice/user-1000.slice/user@1000.service/app.slice/run-p1.scope/job-1-0-1";
        assert_eq!(
            resolve_cgroup_dir(HOST_MOUNTINFO, cgroup).unwrap(),
            Path::new(
                "/sys/fs/cgroup/user.slice/user-1000.slice/user@1000.service/app.slice/run-p1.scope/job-1-0-1"
            )
        );
    }

    #[test]
    fn resolves_the_cgroupns_host_container_job_cgroup() {
        let cgroup =
            "/user.slice/user-1000.slice/user@1000.service/app.slice/run-p1.scope/job-1-0-1";
        assert_eq!(
            resolve_cgroup_dir(CONTAINER_MOUNTINFO, cgroup).unwrap(),
            Path::new("/sys/fs/cgroup/job-1-0-1")
        );
    }

    #[test]
    fn resolves_a_private_cgroup_namespace_root() {
        // A private cgroup namespace rooted at the container's own cgroup
        // shows `0::/`; the mount point itself is the cgroup directory.
        assert_eq!(
            resolve_cgroup_dir(HOST_MOUNTINFO, "/").unwrap(),
            Path::new("/sys/fs/cgroup")
        );
    }

    #[test]
    fn prefers_the_longest_nested_cgroup2_mount_root() {
        let mountinfo = concat!(
            "36 35 0:32 / /sys/fs/cgroup rw - cgroup2 cgroup2 rw\n",
            "37 36 0:33 /user.slice/run-p1.scope /mnt/cg rw - cgroup2 cgroup2 rw\n"
        );
        assert_eq!(
            resolve_cgroup_dir(mountinfo, "/user.slice/run-p1.scope/job-1-0-1").unwrap(),
            Path::new("/mnt/cg/job-1-0-1")
        );
    }

    #[test]
    fn a_mount_root_must_match_on_a_path_boundary() {
        let mountinfo = "36 35 0:32 /a/b /sys/fs/cgroup rw - cgroup2 cgroup2 rw\n";
        assert_eq!(
            resolve_cgroup_dir(mountinfo, "/a/bc/job-1")
                .unwrap_err()
                .to_string(),
            "cargo-memory: cgroup_mount_unresolved: no cgroup2 mount in /proc/self/mountinfo contains `/a/bc/job-1`"
        );
    }

    #[test]
    fn an_unresolved_cgroup_path_is_a_typed_refusal() {
        // The container mount contains only the delegated scope; a cgroup
        // path outside that subtree has no mount to resolve against.
        let err = resolve_cgroup_dir(CONTAINER_MOUNTINFO, "/other.scope/job-1")
            .unwrap_err()
            .to_string();
        assert!(err.contains("cgroup_mount_unresolved"), "{err}");
        assert!(err.contains("/other.scope/job-1"), "{err}");
    }

    #[test]
    fn non_cgroup2_and_malformed_mountinfo_lines_are_ignored() {
        let mountinfo = concat!(
            "not a mountinfo line\n",
            "36 35 0:32 / /sys/fs/cgroup rw - tmpfs tmpfs rw\n",
            "37 36 0:33 / /sys/fs/cgroup rw - cgroup2 cgroup2 rw\n"
        );
        assert_eq!(
            resolve_cgroup_dir(mountinfo, "/job-1").unwrap(),
            Path::new("/sys/fs/cgroup/job-1")
        );
    }
}
