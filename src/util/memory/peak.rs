// SPDX-License-Identifier: MIT OR Apache-2.0
//! Peak resident memory measurement for spawned child processes.
//!
//! The child observer installed here runs on the job thread immediately after
//! a child spawns. It starts a small sampler thread that reads the `VmHWM`
//! field of `/proc/<pid>/status` every 20 ms until the child is reaped, then
//! reports the highest value it saw to the gate. The observer is a generic
//! hook in `cargo-util`, so that crate gains no dependency on Cargo.
//!
//! A rustc wrapper is a process between Cargo and the compiler: with
//! `RUSTC_WRAPPER` set, the direct child is the wrapper and the compiler is
//! its child. Tree mode follows `/proc/<pid>/task/<tid>/children` and samples
//! the whole descendant set, so the estimate is rustc's peak, not the
//! wrapper's. A wrapper run with no descendant and no rustc direct child is a
//! cache hit (kache restored the artifact without starting rustc); it records
//! nothing, keeping the previous real estimate instead of poisoning it.

use std::cell::RefCell;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use super::MemoryGate;

thread_local! {
    /// Unit that the current job thread is building.
    static UNIT_KEY: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Marks the unit that the current thread is building, or clears it.
pub fn set_current_unit_key(key: Option<String>) {
    UNIT_KEY.with(|slot| *slot.borrow_mut() = key);
}

/// Returns the unit marked on the current thread, if any.
pub fn current_unit_key() -> Option<String> {
    UNIT_KEY.with(|slot| slot.borrow().clone())
}

/// Parses the `VmHWM:` line of `/proc/<pid>/status`, in bytes.
///
/// The kernel reports the value in KiB, so it is multiplied by 1024.
pub fn parse_vm_hwm(contents: &str) -> Option<u64> {
    contents.lines().find_map(|line| {
        let rest = line.strip_prefix("VmHWM:")?;
        let kb = rest.split_whitespace().next()?.parse::<u64>().ok()?;
        Some(kb.saturating_mul(1024))
    })
}

/// Reads the peak resident set size of `pid`, in bytes.
///
/// `None` means the process is gone (reaped) or the value is unavailable.
#[cfg(target_os = "linux")]
pub fn read_vm_hwm(pid: u32) -> Option<u64> {
    std::fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|contents| parse_vm_hwm(&contents))
}

/// Reads the peak resident set size of `pid`; unavailable on non-Linux hosts.
#[cfg(not(target_os = "linux"))]
pub fn read_vm_hwm(_pid: u32) -> Option<u64> {
    None
}

/// Receives the measured peak for a unit key.
trait SampleRecorder: Send + Sync {
    /// Records `peak` bytes for `unit_key`.
    fn record(&self, unit_key: &str, peak: u64);
}

struct GateRecorder {
    gate: Arc<MemoryGate>,
}

impl SampleRecorder for GateRecorder {
    fn record(&self, unit_key: &str, peak: u64) {
        self.gate.record_peak(unit_key, peak);
    }
}

/// Installs the child observer that samples every spawned child.
pub fn install(gate: &Arc<MemoryGate>) {
    install_recorder(Arc::new(GateRecorder {
        gate: Arc::clone(gate),
    }));
}

/// Installs a sampler that reports `(unit_key, peak)` to `recorder`.
fn install_recorder(recorder: Arc<dyn SampleRecorder>) {
    let observer: cargo_util::process_builder::ChildObserver = Arc::new(move |pid| {
        let Some(unit_key) = current_unit_key() else {
            return;
        };
        let recorder = Arc::clone(&recorder);
        let _ = thread::Builder::new()
            .name("cargo-peak-mem".to_string())
            .spawn(move || sample(pid, &unit_key, recorder.as_ref()));
    });
    cargo_util::process_builder::set_child_observer(Some(observer));
}

/// Removes the child observer.
pub fn uninstall() {
    cargo_util::process_builder::set_child_observer(None);
}

/// Reads the direct children of every thread of `pid`.
///
/// Linux exposes a process's children per thread in
/// `/proc/<pid>/task/<tid>/children`; reading all threads covers a wrapper
/// that spawns the compiler from a worker thread. Read errors (a vanished
/// process) are ignored.
#[cfg(target_os = "linux")]
fn child_pids(pid: u32) -> Vec<u32> {
    let mut pids = Vec::new();
    let Ok(tasks) = std::fs::read_dir(format!("/proc/{pid}/task")) else {
        return pids;
    };
    for task in tasks.flatten() {
        let Ok(children) = std::fs::read_to_string(task.path().join("children")) else {
            continue;
        };
        for part in children.split_whitespace() {
            if let Ok(child) = part.parse::<u32>() {
                if child != pid && !pids.contains(&child) {
                    pids.push(child);
                }
            }
        }
    }
    pids
}

/// Non-Linux hosts have no `/proc`; tree mode is never enabled there.
#[cfg(not(target_os = "linux"))]
fn child_pids(_pid: u32) -> Vec<u32> {
    Vec::new()
}

/// Reads the highest `VmHWM` over `pid` and its descendants, and whether any
/// descendant was seen. The traversal is bounded so a pathological tree cannot
/// keep the sampler alive.
#[cfg(target_os = "linux")]
fn read_vm_hwm_tree(pid: u32) -> (Option<u64>, bool) {
    let mut peak = read_vm_hwm(pid);
    let mut saw_descendant = false;
    let mut queue = vec![pid];
    let mut visited = 0usize;
    while let Some(parent) = queue.pop() {
        if visited >= 64 {
            break;
        }
        for child in child_pids(parent) {
            if visited >= 64 {
                break;
            }
            visited += 1;
            saw_descendant = true;
            if let Some(value) = read_vm_hwm(child) {
                peak = Some(peak.map_or(value, |current| current.max(value)));
            }
            queue.push(child);
        }
    }
    (peak, saw_descendant)
}

#[cfg(not(target_os = "linux"))]
fn read_vm_hwm_tree(pid: u32) -> (Option<u64>, bool) {
    (read_vm_hwm(pid), false)
}

/// Whether the direct child is itself the compiler (a wrapper that `exec`s
/// rustc instead of spawning it). Linux only; `/proc/<pid>/exe` is the target.
#[cfg(target_os = "linux")]
fn direct_is_rustc(pid: u32) -> bool {
    std::fs::read_link(format!("/proc/{pid}/exe"))
        .ok()
        .and_then(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().starts_with("rustc"))
        })
        .unwrap_or(false)
}

#[cfg(not(target_os = "linux"))]
fn direct_is_rustc(_pid: u32) -> bool {
    false
}

/// Tree mode is on when a rustc wrapper is in play, or when the run asks for it
/// explicitly. The explicit switch covers a `build.rustc-wrapper` that is not
/// present in the process environment.
fn tree_sampling_enabled() -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    let wrapper = std::env::var_os("RUSTC_WRAPPER")
        .map(|value| !value.is_empty())
        .unwrap_or(false);
    let explicit = std::env::var_os("CARGO_MEM_SAMPLE_TREE")
        .map(|value| value.to_string_lossy().as_ref() == "1")
        .unwrap_or(false);
    wrapper || explicit
}

/// A tree-mode run records only when it saw a descendant or the direct child is
/// rustc; a wrapper with neither is a cache hit and must not overwrite the last
/// real estimate with the wrapper's small peak.
fn should_record(tree: bool, saw_descendant: bool, direct_is_compiler: bool) -> bool {
    !tree || saw_descendant || direct_is_compiler
}

fn sample(pid: u32, unit_key: &str, recorder: &dyn SampleRecorder) {
    let tree = tree_sampling_enabled();
    let mut peak = 0u64;
    let mut saw_descendant = false;
    let mut direct_is_compiler = false;
    let mut first = true;
    loop {
        let (value, saw) = if tree {
            read_vm_hwm_tree(pid)
        } else {
            (read_vm_hwm(pid), false)
        };
        if first {
            // The process may already be gone; only a live first read can name
            // the executable. An exec-style wrapper leaves the direct pid as
            // rustc, so this keeps its peak recordable.
            direct_is_compiler = tree && direct_is_rustc(pid);
            first = false;
        }
        saw_descendant |= saw;
        match value {
            Some(value) => peak = peak.max(value),
            // The child was reaped (or `/proc` is unavailable): stop watching.
            None => break,
        }
        thread::sleep(Duration::from_millis(20));
    }
    if !should_record(tree, saw_descendant, direct_is_compiler) {
        return;
    }
    recorder.record(unit_key, peak);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

    /// Serialises the tests that install the process-global child observer.
    static HOOK_LOCK: Mutex<()> = Mutex::new(());

    fn lock_hooks() -> std::sync::MutexGuard<'static, ()> {
        HOOK_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs a short shell command as a real child through `ProcessBuilder`.
    fn run_child(script: &str) {
        let mut command = cargo_util::ProcessBuilder::new("/bin/sh");
        command.arg("-c").arg(script);
        let (_stats, result) =
            command.exec_with_streaming(&mut |_: &str| Ok(()), &mut |_: &str| Ok(()), false, false);
        result.expect("the child process should exit successfully");
    }

    fn wait_for_records(records: &Mutex<Vec<(String, u64)>>, expected: usize) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while records.lock().unwrap().len() < expected {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {expected} sampler records"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn child_observer_is_installed_invoked_and_cleared() {
        let _lock = lock_hooks();
        let pids = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&pids);
        cargo_util::process_builder::set_child_observer(Some(Arc::new(move |pid: u32| {
            sink.lock().unwrap().push(pid);
        })));

        run_child("exit 0");
        cargo_util::process_builder::set_child_observer(None);
        assert_eq!(pids.lock().unwrap().len(), 1);
        assert!(pids.lock().unwrap()[0] > 0);

        run_child("exit 0");
        assert_eq!(pids.lock().unwrap().len(), 1);
    }

    struct VecRecorder {
        records: Arc<Mutex<Vec<(String, u64)>>>,
    }

    impl SampleRecorder for VecRecorder {
        fn record(&self, unit_key: &str, peak: u64) {
            self.records
                .lock()
                .unwrap()
                .push((unit_key.to_string(), peak));
        }
    }

    #[test]
    fn sampler_attributes_peaks_and_stops_after_reaping() {
        let _lock = lock_hooks();
        let records = Arc::new(Mutex::new(Vec::new()));
        install_recorder(Arc::new(VecRecorder {
            records: Arc::clone(&records),
        }));

        set_current_unit_key(Some("unit-a".to_string()));
        run_child("sleep 0.1");
        set_current_unit_key(None);
        wait_for_records(&records, 1);
        {
            let records = records.lock().unwrap();
            assert_eq!(records[0].0, "unit-a");
            assert!(records[0].1 > 0);
        }

        // The sampler must stop once the child is reaped: no extra record.
        thread::sleep(Duration::from_millis(150));
        assert_eq!(records.lock().unwrap().len(), 1);

        set_current_unit_key(Some("unit-b".to_string()));
        run_child("sleep 0.05");
        set_current_unit_key(None);
        wait_for_records(&records, 2);
        {
            let records = records.lock().unwrap();
            assert_eq!(records[1].0, "unit-b");
            assert!(records[1].1 > 0);
        }

        uninstall();
    }

    #[test]
    fn parses_vm_hwm_in_bytes() {
        let contents =
            "Name:\trustc\nVmPeak:\t 4000000 kB\nVmHWM:\t 1048576 kB\nVmRSS:\t 524288 kB\n";
        assert_eq!(parse_vm_hwm(contents), Some(1024 * 1024 * 1024));
    }

    #[test]
    fn missing_vm_hwm_is_none() {
        assert_eq!(parse_vm_hwm("Name:\trustc\nVmRSS:\t 1 kB\n"), None);
        assert_eq!(parse_vm_hwm(""), None);
        assert_eq!(parse_vm_hwm("VmHWM:\t not-a-number kB\n"), None);
    }

    #[test]
    fn picks_the_peak_not_the_current_resident_size() {
        let contents = "VmHWM:\t 9000 kB\nVmRSS:\t 1000 kB\n";
        assert_eq!(parse_vm_hwm(contents), Some(9000 * 1024));
    }

    #[test]
    fn cache_hit_policy_keeps_the_last_real_estimate() {
        assert!(
            should_record(false, false, false),
            "direct mode always records"
        );
        assert!(
            should_record(true, true, false),
            "a seen descendant is measured"
        );
        assert!(
            should_record(true, false, true),
            "an exec-style rustc is measured"
        );
        assert!(
            !should_record(true, false, false),
            "a wrapper with no descendant and no rustc direct child is a cache hit"
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn tree_sampling_sees_a_grandchild() {
        let mut child = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg("sleep 0.5 & wait")
            .spawn()
            .expect("spawn shell");
        let pid = child.id();
        let mut saw_descendant = false;
        let mut peak = None;
        for _ in 0..50 {
            let (value, saw) = read_vm_hwm_tree(pid);
            saw_descendant |= saw;
            peak = peak.or(value);
            if saw_descendant {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let _ = child.kill();
        let _ = child.wait();
        assert!(saw_descendant, "the shell's sleep child must be found");
        assert!(peak.is_some(), "the tree sampler must read a live VmHWM");
    }
}
