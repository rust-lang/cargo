// SPDX-License-Identifier: MIT OR Apache-2.0
//! Cgroup v2 and `/proc` readers for the memory ceiling and live signals.
//!
//! The ceiling is the run's own cgroup v2 `memory.max`; `max` or a missing
//! limit means physical RAM. The live signals are `memory.current` and the
//! `full avg10` line of `memory.pressure` (pressure stall information). On
//! other platforms the readers return `None` so the gate stays inactive.

use std::fs;
use std::path::{Path, PathBuf};

/// Mount point of the cgroup v2 hierarchy.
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

/// Joins a cgroup v2 path with the cgroup mount point.
pub fn join_mount(path: &str, mount: &Path) -> PathBuf {
    mount.join(path.trim_start_matches('/'))
}

/// Parses `memory.max`; `None` means the literal `max` (no hard limit).
pub fn parse_memory_max(contents: &str) -> Option<u64> {
    let contents = contents.trim();
    if contents == "max" {
        return None;
    }
    contents.parse().ok()
}

/// Applies the ceiling fallback: `max` or a missing limit means physical RAM.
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

#[cfg(target_os = "linux")]
fn v2_dir() -> Option<PathBuf> {
    fs::read_to_string("/proc/self/cgroup")
        .ok()
        .and_then(|contents| parse_cgroup_path(&contents))
        .map(|path| join_mount(&path, Path::new(CGROUP_MOUNT)))
}

/// Returns the hard ceiling in bytes: `memory.max`, else physical RAM.
#[cfg(target_os = "linux")]
pub fn ceiling() -> u64 {
    let memory_max = v2_dir()
        .map(|dir| dir.join("memory.max"))
        .and_then(|path| fs::read_to_string(path).ok());
    let mem_total = fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|contents| parse_mem_total(&contents));
    resolve_ceiling(memory_max.as_deref(), mem_total)
}

/// Returns the memory used in the cgroup, in bytes.
#[cfg(target_os = "linux")]
pub fn current() -> Option<u64> {
    v2_dir()
        .map(|dir| dir.join("memory.current"))
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|contents| parse_memory_current(&contents))
}

/// Returns the cgroup's `full avg10` memory pressure, in percentage points.
#[cfg(target_os = "linux")]
pub fn pressure_full_avg10() -> Option<f64> {
    v2_dir()
        .map(|dir| dir.join("memory.pressure"))
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|contents| parse_pressure_full_avg10(&contents))
}

/// Returns the hard ceiling in bytes; non-Linux builds have no cgroup reader.
#[cfg(not(target_os = "linux"))]
pub fn ceiling() -> u64 {
    0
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
}
