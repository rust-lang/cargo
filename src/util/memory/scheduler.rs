// SPDX-License-Identifier: MIT OR Apache-2.0
//! Reservation arithmetic and the memory gate decisions.
//!
//! The scheduler keeps the sum of reservations of the running units and a live
//! hold flag. A unit may start when it fits under the plan and no hold is
//! active; when nothing runs, one unit may always start so a hold or a plan
//! smaller than a single estimate cannot deadlock the build.

/// Minimum `full avg10` memory pressure, in percentage points, that holds jobs.
pub const PRESSURE_HOLD: f64 = 1.0;

/// Scheduler decision state for one build.
#[derive(Debug, Default)]
pub struct Scheduler {
    running_units: usize,
    running_reserved: u64,
    hold: bool,
}

impl Scheduler {
    /// Returns the bytes reserved for `estimate` grown by `margin_percent`.
    ///
    /// The result is `ceil(estimate * (100 + margin) / 100)`, computed in
    /// 128-bit arithmetic and saturated to `u64`.
    pub fn reservation(estimate: u64, margin_percent: u32) -> u64 {
        let scaled =
            (u128::from(estimate) * u128::from(100 + u64::from(margin_percent)) + 99) / 100;
        u64::try_from(scaled).unwrap_or(u64::MAX)
    }

    /// Returns whether a unit needing `reservation` may start under `plan`.
    pub fn can_start(&self, reservation: u64, plan: u64) -> bool {
        if self.running_units == 0 {
            return true;
        }
        if self.hold {
            return false;
        }
        self.running_reserved.saturating_add(reservation) <= plan
    }

    /// Checks and records admission of a unit with `reservation` bytes in one
    /// step, so a caller cannot check and then reserve a different value.
    pub fn try_begin(&mut self, reservation: u64, plan: u64) -> bool {
        if !self.can_start(reservation, plan) {
            return false;
        }
        self.begin(reservation);
        true
    }

    /// Records that a unit with `reservation` bytes started.
    pub fn begin(&mut self, reservation: u64) {
        self.running_units = self.running_units.saturating_add(1);
        self.running_reserved = self.running_reserved.saturating_add(reservation);
    }

    /// Records that a unit with `reservation` bytes finished.
    pub fn end(&mut self, reservation: u64) {
        self.running_units = self.running_units.saturating_sub(1);
        self.running_reserved = self.running_reserved.saturating_sub(reservation);
    }

    /// Updates the live hold from `memory.current` and the PSI `full avg10`.
    ///
    /// The hold applies while the cgroup uses more than the plan or pressure is
    /// at least [`PRESSURE_HOLD`], and clears when both are back below.
    /// Missing readings do not hold.
    pub fn update_hold(
        &mut self,
        current: Option<u64>,
        pressure_full_avg10: Option<f64>,
        plan: u64,
    ) -> bool {
        let current_high = current.is_some_and(|current| current > plan);
        let pressure_high = pressure_full_avg10.is_some_and(|pressure| pressure >= PRESSURE_HOLD);
        self.hold = current_high || pressure_high;
        self.hold
    }

    /// Returns whether the live hold is currently active.
    pub fn hold(&self) -> bool {
        self.hold
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;
    const PLAN: u64 = 48 * GIB;

    #[test]
    fn fits_under_the_plan() {
        let mut scheduler = Scheduler::default();
        scheduler.begin(10 * GIB);
        assert!(scheduler.can_start(20 * GIB, PLAN));
    }

    #[test]
    fn does_not_fit_under_the_plan() {
        let mut scheduler = Scheduler::default();
        scheduler.begin(30 * GIB);
        assert!(!scheduler.can_start(20 * GIB, PLAN));
        assert!(scheduler.can_start(18 * GIB, PLAN));
    }

    #[test]
    fn first_unit_starts_when_nothing_runs() {
        let mut scheduler = Scheduler::default();
        scheduler.update_hold(Some(PLAN + 1), Some(5.0), PLAN);
        assert!(scheduler.hold());
        assert!(scheduler.can_start(PLAN * 4, PLAN));
        scheduler.begin(PLAN * 4);
        assert!(!scheduler.can_start(1, PLAN));
    }

    #[test]
    fn nothing_running_is_tracked_by_count_not_reservation() {
        let mut scheduler = Scheduler::default();
        scheduler.begin(0);
        // A zero-byte reservation still counts as a running unit, so the
        // anti-deadlock rule no longer applies to a second unit.
        assert!(!scheduler.can_start(1, 0));
        scheduler.end(0);
        assert!(scheduler.can_start(1, 0));
    }

    #[test]
    fn pressure_hold_applies_and_clears() {
        let mut scheduler = Scheduler::default();
        scheduler.begin(1 * GIB);
        assert!(scheduler.update_hold(Some(0), Some(1.5), PLAN));
        assert!(!scheduler.can_start(1 * GIB, PLAN));
        // 1.00 percent is the boundary: the spec holds here.
        assert!(scheduler.update_hold(Some(0), Some(1.0), PLAN));
        assert!(!scheduler.can_start(1 * GIB, PLAN));
        // The hold clears only below 1.00 percent.
        assert!(!scheduler.update_hold(Some(0), Some(0.99), PLAN));
        assert!(scheduler.can_start(1 * GIB, PLAN));
    }

    #[test]
    fn missing_pressure_does_not_hold_when_current_is_clear() {
        let mut scheduler = Scheduler::default();
        scheduler.begin(1 * GIB);
        assert!(!scheduler.update_hold(Some(0), None, PLAN));
        assert!(scheduler.can_start(1 * GIB, PLAN));
    }

    #[test]
    fn memory_above_the_plan_holds_until_it_settles() {
        let mut scheduler = Scheduler::default();
        scheduler.begin(1 * GIB);
        assert!(scheduler.update_hold(Some(PLAN + 1), None, PLAN));
        assert!(!scheduler.can_start(1 * GIB, PLAN));
        assert!(scheduler.update_hold(Some(PLAN + 1), Some(0.0), PLAN));
        assert!(!scheduler.can_start(1 * GIB, PLAN));
        assert!(!scheduler.update_hold(Some(PLAN), Some(0.0), PLAN));
        assert!(scheduler.can_start(1 * GIB, PLAN));
    }

    #[test]
    fn missing_readings_do_not_hold() {
        let mut scheduler = Scheduler::default();
        scheduler.begin(1 * GIB);
        assert!(!scheduler.update_hold(None, None, PLAN));
        assert!(scheduler.can_start(1 * GIB, PLAN));
    }

    #[test]
    fn a_cleared_hold_admits_the_remaining_plan_again() {
        let mut scheduler = Scheduler::default();
        assert!(scheduler.try_begin(4 * GIB, PLAN));
        assert!(scheduler.update_hold(Some(PLAN + 1), Some(0.0), PLAN));
        assert!(!scheduler.can_start(4 * GIB, PLAN));
        assert!(!scheduler.update_hold(Some(PLAN), Some(0.0), PLAN));
        // After the hold clears the next admission round can fill the plan
        // (11 further 4 GiB units) instead of staying at one unit.
        let mut admitted = 0;
        while scheduler.try_begin(4 * GIB, PLAN) {
            admitted += 1;
        }
        assert_eq!(admitted, 11);
    }

    #[test]
    fn failed_admission_does_not_change_the_reservation() {
        let mut scheduler = Scheduler::default();
        assert!(scheduler.try_begin(30 * GIB, PLAN));
        assert!(!scheduler.try_begin(30 * GIB, PLAN));
        // The failed attempt left the running reservation at 30 GiB.
        assert!(scheduler.can_start(18 * GIB, PLAN));
        assert!(!scheduler.can_start(19 * GIB, PLAN));
    }

    #[test]
    fn margin_math_is_in_percent() {
        assert_eq!(Scheduler::reservation(1000, 10), 1100);
        assert_eq!(Scheduler::reservation(1000, 0), 1000);
        assert_eq!(Scheduler::reservation(1, 1000), 11);
        assert_eq!(Scheduler::reservation(1, 1), 2);
        assert_eq!(Scheduler::reservation(101, 10), 112);
        assert_eq!(Scheduler::reservation(4 * GIB, 10), 4_724_464_026);
        assert_eq!(Scheduler::reservation(u64::MAX, 1000), u64::MAX);
    }

    #[test]
    fn end_releases_the_reservation() {
        let mut scheduler = Scheduler::default();
        scheduler.begin(20 * GIB);
        assert!(!scheduler.can_start(30 * GIB, PLAN));
        scheduler.end(20 * GIB);
        assert!(scheduler.can_start(30 * GIB, PLAN));
    }
}
