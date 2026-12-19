// SPDX-License-Identifier: MIT OR Apache-2.0
//! Memory-aware job scheduling for the Linux (x86_64 and aarch64) Cargo prototype.
//!
//! The gate keeps the hard ceiling of the build (the run's cgroup v2
//! `memory.max`, or physical RAM), reserves each unit's measured peak plus a
//! margin, and lets a unit start only when the sum of the running
//! reservations stays within the plan (ceiling minus reserve). A live hold
//! applies while the cgroup uses more than the plan or reports memory
//! pressure. Settings are environment variables only; see [`Settings`].
//!
//! Peak memory is sampled from `/proc/<pid>/status` while a rustc or
//! build-script child runs, using the generic child-observer hook in
//! `cargo-util`; the estimate store in the target directory holds the most
//! recent peaks per unit.

mod cgroup;
mod peak;
mod scheduler;
mod settings;
mod store;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use tracing::debug;

use self::peak as peak_memory;
use self::scheduler::Scheduler;
use self::store::EstimateStore;
use crate::compiler::{CompileMode, Unit};
use crate::util::CargoResult;

pub use self::settings::Settings;

/// The memory gate held by the job queue for one build.
pub struct MemoryGate {
    settings: Settings,
    /// Hard ceiling minus reserve, in bytes.
    plan: u64,
    store_path: PathBuf,
    inner: Mutex<GateInner>,
}

struct GateInner {
    scheduler: Scheduler,
    store: EstimateStore,
    /// Reservation token to (unit key, reserved bytes) for running units.
    running: HashMap<u64, (String, u64)>,
    /// Peak reported by the sampler, waiting to be stored when the unit ends.
    pending_peaks: HashMap<String, u64>,
    next_token: u64,
}

fn insert_running(inner: &mut GateInner, key: String, reservation: u64) -> u64 {
    let token = inner.next_token;
    inner.next_token = inner.next_token.wrapping_add(1);
    inner.running.insert(token, (key, reservation));
    token
}

impl MemoryGate {
    /// Builds the gate for a build whose target directory is `target_dir`.
    ///
    /// Returns `None` when `CARGO_MEM_SCHED=off` or on a non-Linux host, which
    /// restores stock behaviour exactly.
    pub fn new(target_dir: &Path) -> CargoResult<Option<Arc<MemoryGate>>> {
        let settings = Settings::from_env()?;
        if !settings.enabled {
            return Ok(None);
        }
        if !cfg!(target_os = "linux") {
            debug!("memory-aware scheduling is only available on Linux");
            return Ok(None);
        }
        let ceiling = cgroup::ceiling()?;
        let plan = ceiling.saturating_sub(settings.reserve);
        let store_path = EstimateStore::path(target_dir);
        let store = EstimateStore::load(&store_path);
        debug!(
            ceiling,
            plan,
            reserve = settings.reserve,
            margin = settings.margin,
            default_job = settings.default_job,
            "memory-aware scheduling enabled"
        );
        Ok(Some(Arc::new(MemoryGate {
            settings,
            plan,
            store_path,
            inner: Mutex::new(GateInner {
                scheduler: Scheduler::default(),
                store,
                running: HashMap::new(),
                pending_peaks: HashMap::new(),
                next_token: 0,
            }),
        })))
    }

    /// Tries to admit `unit`, computing its estimate and reservation, checking
    /// the plan and recording the reservation under one lock.
    ///
    /// Returns the reservation token, or `None` when the unit must wait.
    pub fn try_reserve(&self, unit: &Unit) -> Option<u64> {
        let key = unit_key(unit);
        let mut inner = self.lock();
        let estimate = inner.store.estimate(&key, self.settings.default_job);
        let reservation = Scheduler::reservation(estimate, self.settings.margin);
        if !inner.scheduler.try_begin(reservation, self.plan) {
            return None;
        }
        Some(insert_running(&mut inner, key, reservation))
    }

    /// Reserves `unit` regardless of the plan, for the anti-deadlock first
    /// unit only.
    pub fn force_reserve(&self, unit: &Unit) -> u64 {
        let key = unit_key(unit);
        let mut inner = self.lock();
        let estimate = inner.store.estimate(&key, self.settings.default_job);
        let reservation = Scheduler::reservation(estimate, self.settings.margin);
        inner.scheduler.begin(reservation);
        insert_running(&mut inner, key, reservation)
    }

    /// Releases an admission that failed before the job started.
    pub fn cancel(&self, token: u64) {
        let mut inner = self.lock();
        if let Some((_key, reservation)) = inner.running.remove(&token) {
            inner.scheduler.end(reservation);
        }
    }

    /// Releases the reservation `token` and writes a measured peak back.
    pub fn finish(&self, token: u64) {
        let mut inner = self.lock();
        let Some((key, reservation)) = inner.running.remove(&token) else {
            return;
        };
        inner.scheduler.end(reservation);
        let Some(peak) = inner.pending_peaks.remove(&key) else {
            return;
        };
        inner.store.record(&key, peak);
        if let Err(err) = inner.store.save(&self.store_path) {
            debug!("failed to write memory estimate store: {err:#}");
        }
    }

    /// Records a measured peak until the unit finishes.
    ///
    /// When the sampler outlives the unit's `Finish` message the peak is stored
    /// immediately, so a reaped child is never lost to the race.
    pub fn record_peak(&self, key: &str, peak: u64) {
        if peak == 0 {
            return;
        }
        let mut inner = self.lock();
        let entry = inner.pending_peaks.entry(key.to_string()).or_insert(0);
        *entry = (*entry).max(peak);
        if !inner
            .running
            .values()
            .any(|(running, _)| running.as_str() == key)
        {
            let peak = inner.pending_peaks.remove(key).unwrap_or(0);
            inner.store.record(key, peak);
            if let Err(err) = inner.store.save(&self.store_path) {
                debug!("failed to write memory estimate store: {err:#}");
            }
        }
    }

    /// Reads the live cgroup signals and updates the hold.
    pub fn refresh_live(&self) {
        let current = cgroup::current();
        let pressure = cgroup::pressure_full_avg10();
        let mut inner = self.lock();
        let was_holding = inner.scheduler.hold();
        let holding = inner.scheduler.update_hold(current, pressure, self.plan);
        if holding != was_holding {
            debug!(
                holding,
                current = ?current,
                pressure = ?pressure,
                plan = self.plan,
                "memory live gate changed"
            );
        }
    }

    /// Installs the process sampling hooks for this gate.
    pub fn install_hooks(gate: &Arc<MemoryGate>) {
        peak_memory::install(gate);
    }

    /// Removes the process sampling hooks.
    pub fn uninstall_hooks() {
        peak_memory::uninstall();
    }

    fn lock(&self) -> MutexGuard<'_, GateInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Returns the store key for `unit`.
///
/// The key is `v1:<package name>@<package version>::<target
/// name>::<target kind>::<profile name>::<compile mode>`, using the names
/// Cargo reports for the unit.
pub fn unit_key(unit: &Unit) -> String {
    format!(
        "v1:{}@{}::{}::{}::{}::{}",
        unit.pkg.name(),
        unit.pkg.version(),
        unit.target.name(),
        unit.target.kind().description(),
        unit.profile.name,
        mode_name(unit.mode),
    )
}

/// Returns Cargo's name for a compile mode.
pub fn mode_name(mode: CompileMode) -> &'static str {
    match mode {
        CompileMode::Test => "test",
        CompileMode::Build => "build",
        CompileMode::Check { .. } => "check",
        CompileMode::Doc => "doc",
        CompileMode::Doctest => "doctest",
        CompileMode::Docscrape => "docscrape",
        CompileMode::RunCustomBuild => "run-custom-build",
    }
}

/// Returns how many jobserver tokens to request for the active and pending
/// units, counting the implicit token and requests already in flight.
pub fn jobserver_token_deficit(
    active: usize,
    pending: usize,
    jobs: u32,
    held_tokens: usize,
    outstanding_requests: usize,
) -> usize {
    let wanted = active.saturating_add(pending).min(jobs as usize);
    let available = held_tokens
        .saturating_add(1)
        .saturating_add(outstanding_requests);
    wanted.saturating_sub(available)
}

/// Marks the current job thread's unit and clears it again on drop.
pub struct UnitKeyGuard;

impl UnitKeyGuard {
    /// Marks `key` as the unit that the current thread builds.
    pub fn set(key: &str) -> UnitKeyGuard {
        peak_memory::set_current_unit_key(Some(key.to_string()));
        UnitKeyGuard
    }
}

impl Drop for UnitKeyGuard {
    fn drop(&mut self) {
        peak_memory::set_current_unit_key(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_token_requests_restore_concurrency_after_a_hold() {
        // One running unit plus 15 pending under -j16 need 15 extra tokens;
        // outstanding requests are not counted twice.
        assert_eq!(jobserver_token_deficit(1, 15, 16, 0, 0), 15);
        assert_eq!(jobserver_token_deficit(1, 15, 16, 0, 15), 0);
        assert_eq!(jobserver_token_deficit(1, 15, 16, 5, 0), 10);
        // Never request more than the `-j` bound.
        assert_eq!(jobserver_token_deficit(4, 20, 16, 15, 0), 0);
        // The implicit token already covers a single unit.
        assert_eq!(jobserver_token_deficit(0, 1, 16, 0, 0), 0);
        assert_eq!(jobserver_token_deficit(1, 15, 2, 0, 0), 1);
    }

    #[test]
    fn compile_mode_names_match_cargo() {
        assert_eq!(mode_name(CompileMode::Build), "build");
        assert_eq!(mode_name(CompileMode::Test), "test");
        assert_eq!(mode_name(CompileMode::Check { test: false }), "check");
        assert_eq!(mode_name(CompileMode::Doc), "doc");
        assert_eq!(mode_name(CompileMode::Doctest), "doctest");
        assert_eq!(mode_name(CompileMode::Docscrape), "docscrape");
        assert_eq!(mode_name(CompileMode::RunCustomBuild), "run-custom-build");
    }
}
