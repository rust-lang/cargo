//! dep-info files for external build system integration.
//! See [`output_depinfo`] for more.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use cargo_util::collections::HashSet;
use cargo_util::paths;
use cargo_util::paths::normalize_path;
use tracing::debug;

use super::{BuildRunner, FileFlavor, Unit, fingerprint};
use crate::util::{CargoResult, internal};

/// Basically just normalizes a given path and converts it to a string.
fn render_filename<P: AsRef<Path>>(path: P, basedir: Option<&str>) -> CargoResult<String> {
    fn wrap_path(path: &Path) -> CargoResult<String> {
        path.to_str()
            .ok_or_else(|| internal(format!("path `{:?}` not utf-8", path)))
            .map(|f| f.replace(" ", "\\ "))
    }

    let path = path.as_ref();
    if let Some(basedir) = basedir {
        let norm_path = normalize_path(path);
        let norm_basedir = normalize_path(basedir.as_ref());
        match norm_path.strip_prefix(norm_basedir) {
            Ok(relpath) => wrap_path(relpath),
            _ => wrap_path(path),
        }
    } else {
        wrap_path(path)
    }
}

/// Collects all dependencies of the `unit` for the output dep info file.
///
/// Dependencies will be stored in `deps`, including:
///
/// * dependencies from [fingerprint dep-info]
/// * paths from `rerun-if-changed` build script instruction
/// * ...and traverse transitive dependencies recursively
///
/// [fingerprint dep-info]: super::fingerprint#fingerprint-dep-info-files
fn add_deps_for_unit(
    deps: &mut BTreeSet<PathBuf>,
    build_runner: &mut BuildRunner<'_, '_>,
    unit: &Unit,
    visited: &mut HashSet<Unit>,
) -> CargoResult<()> {
    if !visited.insert(unit.clone()) {
        return Ok(());
    }

    // units representing the execution of a build script don't actually
    // generate a dep info file, so we just keep on going below
    if !unit.mode.is_run_custom_build() {
        // Add dependencies from rustc dep-info output (stored in fingerprint directory)
        let dep_info_loc = fingerprint::dep_info_loc(build_runner, unit);
        if let Some(paths) = fingerprint::parse_dep_info(
            unit.pkg.root(),
            build_runner.files().host_build_root(),
            build_runner.bcx.ws.root(),
            &dep_info_loc,
        )? {
            for path in paths.files.into_keys() {
                deps.insert(path);
            }
        } else {
            debug!(
                "can't find dep_info for {:?} {}",
                unit.pkg.package_id(),
                unit.target
            );
            return Err(internal("dep_info missing"));
        }
    }

    // Add rerun-if-changed dependencies
    if let Some(metadata_vec) = build_runner.find_build_script_metadatas(unit) {
        for metadata in metadata_vec {
            if let Some(output) = build_runner
                .build_script_outputs
                .lock()
                .unwrap()
                .get(metadata)
            {
                for path in &output.rerun_if_changed {
                    let package_root = unit.pkg.root();

                    let path = if path.as_os_str().is_empty() {
                        // Joining with an empty path causes Rust to add a trailing path separator.
                        // On Windows, this would add an invalid trailing backslash to the .d file.
                        package_root.to_path_buf()
                    } else {
                        // The paths we have saved from the unit are of arbitrary relativeness and
                        // may be relative to the crate root of the dependency.
                        package_root.join(path)
                    };

                    deps.insert(path);
                }
            }
        }
    }

    // Recursively traverse all transitive dependencies
    let unit_deps = Vec::from(build_runner.unit_deps(unit)); // Create vec due to mutable borrow.
    for dep in unit_deps {
        if dep.unit.is_local() {
            add_deps_for_unit(deps, build_runner, &dep.unit, visited)?;
        }
    }
    Ok(())
}

/// Save a `.d` dep-info file for the given unit. This is the third kind of
/// dep-info mentioned in [`fingerprint`] module.
///
/// Argument `unit` is expected to be the root unit, which will be uplifted.
///
/// Cargo emits its own dep-info files in the output directory. This is
/// only done for every "uplifted" artifact. These are intended to be used
/// with external build systems so that they can detect if Cargo needs to be
/// re-executed.
///
/// It includes all the entries from the `rustc` dep-info file, and extends it
/// with any `rerun-if-changed` entries from build scripts. It also includes
/// sources from any path dependencies. Registry dependencies are not included
/// under the assumption that changes to them can be detected via changes to
/// `Cargo.lock`.
///
/// [`fingerprint`]: super::fingerprint#dep-info-files
pub fn output_depinfo(build_runner: &mut BuildRunner<'_, '_>, unit: &Unit) -> CargoResult<()> {
    let bcx = build_runner.bcx;
    let basedir_string;
    let basedir = match bcx.gctx.build_config()?.dep_info_basedir.clone() {
        Some(value) => {
            basedir_string = value
                .resolve(bcx.gctx.cwd())
                .as_os_str()
                .to_str()
                .ok_or_else(|| anyhow::format_err!("build.dep-info-basedir path not utf-8"))?
                .to_string();
            Some(basedir_string.as_str())
        }
        None => None,
    };

    // Avoid walking shared dependencies once per root when there is no `.d` file to write.
    let outputs = build_runner.outputs(unit)?;
    let mut destinations = outputs
        .iter()
        .filter_map(|o| match o.flavor {
            FileFlavor::DebugInfo
            | FileFlavor::Auxiliary
            | FileFlavor::Sbom
            | FileFlavor::Unremap => None,
            _ => o.hardlink.as_deref(),
        })
        .peekable();
    if destinations.peek().is_none() {
        return Ok(());
    }

    let mut deps = BTreeSet::new();
    let mut visited = HashSet::default();
    let success = add_deps_for_unit(&mut deps, build_runner, unit, &mut visited).is_ok();
    let deps = deps
        .iter()
        .map(|f| render_filename(f, basedir))
        .collect::<CargoResult<Vec<_>>>()?;

    let mut seen = HashSet::default();
    for link_dst in destinations {
        let output_path = link_dst.with_extension("d");
        // Outputs can share one dep-info file, like `libfoo.a` and `libfoo.so`.
        // Only the first one is named in it, otherwise they would overwrite
        // each other on every build.
        if !seen.insert(output_path.clone()) {
            continue;
        }
        if success {
            let mut contents = render_filename(link_dst, basedir)?;
            contents.push(':');
            for dep in &deps {
                contents.push(' ');
                contents.push_str(dep);
            }
            contents.push('\n');

            // If nothing changed don't recreate the file which could alter
            // its mtime. Read it separately instead of opening it for
            // writing, as an unchanged file may be read-only.
            let unchanged = paths::read_bytes(&output_path)
                .is_ok_and(|previous| previous == contents.as_bytes());
            if !unchanged {
                paths::write(&output_path, contents)?;
            }

        // dep-info generation failed, so delete output file. This will
        // usually cause the build system to always rerun the build
        // rule, which is correct if inefficient.
        } else if output_path.exists() {
            paths::remove_file(output_path)?;
        }
    }
    Ok(())
}
