// SPDX-License-Identifier: MIT OR Apache-2.0
//! Peak resident memory measurement for spawned child processes.
//!
//! The child observer installed here runs on the job thread immediately after
//! a child spawns. It starts a small sampler thread that reads the `VmHWM`
//! field of `/proc/<pid>/status` every 20 ms until the child is reaped, then
//! reports the highest value it saw to the gate. The observer is a generic
//! hook in `cargo-util`, so that crate gains no dependency on Cargo.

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

fn sample(pid: u32, unit_key: &str, recorder: &dyn SampleRecorder) {
    let mut peak = 0u64;
    loop {
        match read_vm_hwm(pid) {
            Some(value) => peak = peak.max(value),
            // The child was reaped (or `/proc` is unavailable): stop watching.
            None => break,
        }
        thread::sleep(Duration::from_millis(20));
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
}
