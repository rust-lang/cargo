//! Timing tracking.
//!
//! This module implements some simple tracking information for timing of how
//! long it takes for different units to compile.

pub mod report;

use std::io::BufWriter;
use std::path::Path;
use std::time::{Duration, Instant};

use cargo_util::collections::HashMap;
use cargo_util::paths;

use super::CompileMode;
use super::Unit;
use super::UnitIndex;
use crate::compiler::BuildContext;
use crate::compiler::BuildRunner;
use crate::compiler::job_queue::JobId;
use crate::ops::cargo_report::timings::prepare_context;
use crate::util::cpu::State;
use crate::util::log_message::{DiskUsage, LogMessage};
use crate::util::style;
use crate::util::{CargoResult, GlobalContext};

struct ActiveUnit {
    unit: Unit,
    peak_memory: Option<u64>,
}

/// Tracking information for the entire build.
///
/// Methods on this structure are generally called from the main thread of a
/// running [`JobQueue`] instance (`DrainState` in specific) when the queue
/// receives messages from spawned off threads.
///
/// [`JobQueue`]: super::JobQueue
pub struct Timings<'gctx> {
    gctx: &'gctx GlobalContext,
    /// Whether or not timings should be captured.
    enabled: bool,
    /// When Cargo started.
    start: Instant,
    /// A summary of the root units.
    ///
    /// A map from unit to index.
    unit_to_index: HashMap<Unit, UnitIndex>,
    /// Units that are in the process of being built.
    /// When they finish, they are removed and their metrics are logged.
    active: HashMap<JobId, ActiveUnit>,
    /// Last recorded state of the system's CPUs and when it happened
    last_cpu_state: Option<State>,
    last_cpu_recording: Instant,
    /// Recorded CPU states, stored as tuples. First element is when the
    /// recording was taken and second element is percentage usage of the
    /// system.
    cpu_usage: Vec<(f64, f64)>,
}

/// Section of compilation (e.g. frontend, backend, linking).
#[derive(Copy, Clone, serde::Serialize)]
pub struct CompilationSection {
    /// Start of the section, as an offset in seconds from `UnitTime::start`.
    pub start: f64,
    /// End of the section, as an offset in seconds from `UnitTime::start`.
    pub end: Option<f64>,
}

/// Data for a single compilation unit, prepared for serialization to JSON.
///
/// This is used by the HTML report's JavaScript to render the pipeline graph.
#[derive(serde::Serialize)]
pub struct UnitData {
    pub i: UnitIndex,
    pub name: String,
    pub version: String,
    pub mode: String,
    pub target: String,
    pub features: Vec<String>,
    pub start: f64,
    pub duration: f64,
    /// Peak resident set size of the unit's process, in bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peak_memory: Option<u64>,
    pub unblocked_units: Vec<UnitIndex>,
    pub unblocked_rmeta_units: Vec<UnitIndex>,
    pub sections: Option<Vec<(report::SectionName, report::SectionData)>>,
}

impl<'gctx> Timings<'gctx> {
    pub fn new(bcx: &BuildContext<'_, 'gctx>) -> Timings<'gctx> {
        let start = bcx.gctx.invocation_instant();
        let enabled = bcx.logger.is_some();

        if !enabled {
            return Timings {
                gctx: bcx.gctx,
                enabled,
                start,
                unit_to_index: HashMap::default(),
                active: HashMap::default(),
                last_cpu_state: None,
                last_cpu_recording: Instant::now(),
                cpu_usage: Vec::new(),
            };
        }

        let last_cpu_state = match State::current() {
            Ok(state) => Some(state),
            Err(e) => {
                tracing::info!("failed to get CPU state, CPU tracking disabled: {:?}", e);
                None
            }
        };

        Timings {
            gctx: bcx.gctx,
            enabled,
            start,
            unit_to_index: bcx.unit_to_index.clone(),
            active: HashMap::default(),
            last_cpu_state,
            last_cpu_recording: Instant::now(),
            cpu_usage: Vec::new(),
        }
    }

    /// Mark that a unit has started running.
    pub fn unit_start(&mut self, build_runner: &BuildRunner<'_, '_>, id: JobId, unit: Unit) {
        let Some(logger) = build_runner.bcx.logger else {
            return;
        };
        let mut target = if unit.target.is_lib()
            && matches!(unit.mode, CompileMode::Build | CompileMode::Check { .. })
        {
            // Special case for brevity, since most dependencies hit this path.
            "".to_string()
        } else {
            format!(" {}", unit.target.description_named())
        };
        match unit.mode {
            CompileMode::Test => target.push_str(" (test)"),
            CompileMode::Build => {}
            CompileMode::Check { test: true } => target.push_str(" (check-test)"),
            CompileMode::Check { test: false } => target.push_str(" (check)"),
            CompileMode::Doc { .. } => target.push_str(" (doc)"),
            CompileMode::Doctest => target.push_str(" (doc test)"),
            CompileMode::Docscrape => target.push_str(" (doc scrape)"),
            CompileMode::RunCustomBuild => target.push_str(" (run)"),
        }
        let start = self.start.elapsed().as_secs_f64();
        logger.log(LogMessage::UnitStarted {
            index: self.unit_to_index[&unit],
            elapsed: start,
        });

        assert!(
            self.active
                .insert(
                    id,
                    ActiveUnit {
                        unit,
                        peak_memory: None,
                    },
                )
                .is_none()
        );
    }

    /// Mark that the `.rmeta` file as generated.
    pub fn unit_rmeta_finished(
        &mut self,
        build_runner: &BuildRunner<'_, '_>,
        id: JobId,
        unblocked: Vec<&Unit>,
    ) {
        let Some(logger) = build_runner.bcx.logger else {
            return;
        };
        // `id` may not always be active. "fresh" units unconditionally
        // generate `Message::Finish`, but this active map only tracks dirty
        // units.
        let Some(active) = self.active.get(&id) else {
            return;
        };
        let elapsed = self.start.elapsed().as_secs_f64();

        let unblocked = unblocked.iter().map(|u| self.unit_to_index[u]).collect();
        logger.log(LogMessage::UnitRmetaFinished {
            index: self.unit_to_index[&active.unit],
            elapsed,
            unblocked,
        });
    }

    /// Mark that a unit has finished running.
    pub fn unit_finished(
        &mut self,
        build_runner: &BuildRunner<'_, '_>,
        id: JobId,
        unblocked: Vec<&Unit>,
    ) {
        let Some(logger) = build_runner.bcx.logger else {
            return;
        };
        // See note above in `unit_rmeta_finished`, this may not always be active.
        let Some(active) = self.active.remove(&id) else {
            return;
        };
        let index = self.unit_to_index[&active.unit];
        self.emit_unit_metrics(build_runner, &active, index);
        let elapsed = self.start.elapsed().as_secs_f64();

        let unblocked = unblocked.iter().map(|u| self.unit_to_index[u]).collect();
        logger.log(LogMessage::UnitFinished {
            index,
            elapsed,
            unblocked,
        });
    }

    /// Emit metrics for a unit that failed before finishing normally.
    pub fn unit_failed(&mut self, build_runner: &BuildRunner<'_, '_>, id: JobId) {
        if build_runner.bcx.logger.is_none() {
            return;
        }
        let Some(active) = self.active.remove(&id) else {
            return;
        };
        let index = self.unit_to_index[&active.unit];
        self.emit_unit_metrics(build_runner, &active, index);
    }

    /// Handle the start/end of a compilation section.
    pub fn unit_section_timing(
        &mut self,
        build_runner: &BuildRunner<'_, '_>,
        id: JobId,
        section_timing: &SectionTiming,
    ) {
        let Some(logger) = build_runner.bcx.logger else {
            return;
        };
        let Some(active) = self.active.get(&id) else {
            return;
        };
        let elapsed = self.start.elapsed().as_secs_f64();

        let index = self.unit_to_index[&active.unit];
        let section = section_timing.name.clone();
        logger.log(match section_timing.event {
            SectionTimingEvent::Start => LogMessage::UnitSectionStarted {
                index,
                elapsed,
                section,
            },
            SectionTimingEvent::End => LogMessage::UnitSectionFinished {
                index,
                elapsed,
                section,
            },
        })
    }

    /// Record the peak memory usage (in bytes) of a unit's process.
    pub fn unit_peak_memory(&mut self, build_runner: &BuildRunner<'_, '_>, id: JobId, bytes: u64) {
        if build_runner.bcx.logger.is_none() {
            return;
        }
        let Some(active) = self.active.get_mut(&id) else {
            return;
        };
        active.peak_memory = Some(active.peak_memory.map_or(bytes, |prev| prev.max(bytes)));
    }

    fn emit_unit_metrics(
        &self,
        build_runner: &BuildRunner<'_, '_>,
        active: &ActiveUnit,
        index: UnitIndex,
    ) {
        let Some(logger) = build_runner.bcx.logger else {
            return;
        };
        let files = build_runner.files();
        // Doc and doc-test units have `pkg_dir() == None` and share a hash directory
        // per package while writing outputs outside the build unit directory.
        let disk = files.metadata(&active.unit).pkg_dir().and_then(|_| {
            let dir = files.build_unit_dir(&active.unit);
            dir_apparent_size(&dir).map(|build| DiskUsage { build })
        });
        if active.peak_memory.is_some() || disk.is_some() {
            logger.log(LogMessage::UnitMetrics {
                index,
                peak_memory: active.peak_memory,
                disk,
            });
        }
    }

    /// Take a sample of CPU usage
    pub fn record_cpu(&mut self) {
        if !self.enabled {
            return;
        }
        let Some(prev) = &mut self.last_cpu_state else {
            return;
        };
        // Don't take samples too frequently, even if requested.
        let now = Instant::now();
        if self.last_cpu_recording.elapsed() < Duration::from_millis(100) {
            return;
        }
        let current = match State::current() {
            Ok(s) => s,
            Err(e) => {
                tracing::info!("failed to get CPU state: {:?}", e);
                return;
            }
        };
        let pct_idle = current.idle_since(prev);
        *prev = current;
        self.last_cpu_recording = now;
        let dur = now.duration_since(self.start).as_secs_f64();
        self.cpu_usage.push((dur, 100.0 - pct_idle));
    }

    /// Call this when all units are finished.
    pub fn finished(
        &mut self,
        build_runner: &BuildRunner<'_, '_>,
        error: &Option<anyhow::Error>,
    ) -> CargoResult<()> {
        if let Some(logger) = build_runner.bcx.logger
            && let Some(logs) = logger.get_logs()
        {
            let timings_path = build_runner
                .files()
                .timings_dir()
                .expect("artifact-dir was not locked");
            paths::create_dir_all(&timings_path)?;
            let run_id = logger.run_id();
            let filename = timings_path.join(format!("cargo-timing-{run_id}.html"));
            let mut f = BufWriter::new(paths::create(&filename)?);

            let mut ctx = prepare_context(logs.into_iter(), run_id, false)?;
            ctx.error = error;
            ctx.cpu_usage = &self.cpu_usage;
            report::write_html(ctx, &mut f)?;

            let unstamped_filename = timings_path.join("cargo-timing.html");
            paths::link_or_copy(&filename, &unstamped_filename)?;

            let mut shell = self.gctx.shell();
            let timing_path = std::env::current_dir().unwrap_or_default().join(&filename);
            let link = shell.err_file_hyperlink(&timing_path);
            let msg = format!("report saved to {link}{}{link:#}", timing_path.display(),);
            shell.status_with_color("Timing", msg, &style::NOTE)?;
        }
        Ok(())
    }
}

/// Start or end of a section timing.
#[derive(serde::Deserialize, Debug)]
#[serde(rename_all = "kebab-case")]
pub enum SectionTimingEvent {
    Start,
    End,
}

/// Represents a certain section (phase) of rustc compilation.
/// It is emitted by rustc when the `--json=timings` flag is used.
#[derive(serde::Deserialize, Debug)]
pub struct SectionTiming {
    pub name: String,
    pub event: SectionTimingEvent,
}

/// Returns the apparent size in bytes of all regular files under `dir`,
/// without following symlinks.
///
/// Returns `None` if `dir` does not exist or is not a real directory.
/// Unreadable entries are logged and skipped so metric collection cannot fail a build.
fn dir_apparent_size(dir: &Path) -> Option<u64> {
    if !std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir()) {
        return None;
    }

    #[cfg(unix)]
    let mut seen_inodes = cargo_util::collections::HashSet::default();
    let mut total = 0u64;

    for entry in walkdir::WalkDir::new(dir).follow_links(false) {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                tracing::warn!("failed to walk `{}`: {e}", dir.display());
                continue;
            }
        };
        let meta = match entry.metadata() {
            Ok(meta) => meta,
            Err(e) => {
                tracing::warn!("failed to stat `{}`: {e}", entry.path().display());
                continue;
            }
        };
        if !meta.is_file() {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if !seen_inodes.insert((meta.dev(), meta.ino())) {
                continue;
            }
        }
        total = total.saturating_add(meta.len());
    }

    Some(total)
}

#[cfg(test)]
mod tests {
    use super::dir_apparent_size;

    #[test]
    fn missing_dir_returns_none() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(dir_apparent_size(&tmp.path().join("missing")), None);
    }

    #[test]
    fn empty_dir_returns_zero() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(dir_apparent_size(tmp.path()), Some(0));
    }

    #[test]
    fn sums_nested_files() {
        let tmp = tempfile::tempdir().unwrap();
        let nested = tmp.path().join("out").join("sub");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(tmp.path().join("a"), vec![1u8; 10]).unwrap();
        std::fs::write(nested.join("b"), vec![2u8; 25]).unwrap();
        assert_eq!(dir_apparent_size(tmp.path()), Some(35));
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_not_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let target = outside.path().join("outside");
        std::fs::write(&target, vec![0u8; 100]).unwrap();
        std::fs::write(tmp.path().join("real"), vec![0u8; 7]).unwrap();
        std::os::unix::fs::symlink(&target, tmp.path().join("link")).unwrap();
        std::os::unix::fs::symlink(outside.path(), tmp.path().join("link_dir")).unwrap();
        assert_eq!(dir_apparent_size(tmp.path()), Some(7));
        assert_eq!(dir_apparent_size(&tmp.path().join("link_dir")), None);
    }

    #[cfg(unix)]
    #[test]
    fn hardlinks_counted_once() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        std::fs::write(&a, vec![0u8; 42]).unwrap();
        std::fs::hard_link(&a, &b).unwrap();
        assert_eq!(dir_apparent_size(tmp.path()), Some(42));
    }
}
