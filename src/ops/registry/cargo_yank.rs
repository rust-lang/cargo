//! Interacts with the registry [yank] and [unyank] API.
//!
//! [yank]: https://doc.rust-lang.org/nightly/cargo/reference/registry-web-api.html#yank
//! [unyank]: https://doc.rust-lang.org/nightly/cargo/reference/registry-web-api.html#unyank

use anyhow::Context as _;
use anyhow::bail;
use cargo_credential::Operation;
use cargo_credential::Secret;
use cargo_util_terminal::report::Level;

use crate::context::GlobalContext;
use crate::sources::IndexSummary;
use crate::sources::RegistrySource;
use crate::sources::source::QueryKind;
use crate::sources::source::Source as _;
use crate::util::VersionExt as _;
use crate::util::cache_lock::CacheLockMode;
use crate::util::errors::CargoResult;
use crate::util::important_paths::find_root_manifest_for_wd;
use crate::workspace::Dependency;
use crate::workspace::SourceId;
use crate::workspace::Workspace;

use super::RegistryOrIndex;

pub fn yank(
    gctx: &GlobalContext,
    krate: Option<String>,
    version: Option<String>,
    token: Option<Secret<String>>,
    reg_or_index: Option<RegistryOrIndex>,
    undo: bool,
) -> CargoResult<()> {
    let name = match krate {
        Some(name) => name,
        None => {
            let manifest_path = find_root_manifest_for_wd(gctx.cwd())?;
            let ws = Workspace::new(&manifest_path, gctx)?;
            ws.current()?.package_id().name().to_string()
        }
    };
    let Some(version) = version else {
        bail!("a version must be specified to yank")
    };

    let message = if undo {
        Operation::Unyank {
            name: &name,
            vers: &version,
        }
    } else {
        Operation::Yank {
            name: &name,
            vers: &version,
        }
    };
    let source_ids = super::get_source_id(gctx, reg_or_index.as_ref())?;
    let (mut registry, source) = super::registry(
        gctx,
        &source_ids,
        token.as_ref().map(Secret::as_deref),
        reg_or_index.as_ref(),
        true,
        Some(message),
    )?;

    let package_spec = format!("{}@{}", name, version);
    if undo {
        gctx.shell().status("Unyank", package_spec)?;
        registry.unyank(&name, &version).with_context(|| {
            format!(
                "failed to undo a yank from the registry at {}",
                registry.host()
            )
        })?;
    } else {
        gctx.shell().status("Yank", &package_spec)?;
        registry
            .yank(&name, &version)
            .with_context(|| format!("failed to yank from the registry at {}", registry.host()))?;

        if let Err(e) =
            warn_no_newer_version(gctx, &source, source_ids.replacement, &name, &version)
        {
            tracing::warn!("failed to check for a newer version of `{package_spec}`: {e:?}");
        }
    }

    Ok(())
}

/// Warns when registry has no newer version compatible with the yanked one.
fn warn_no_newer_version(
    gctx: &GlobalContext,
    source: &RegistrySource<'_>,
    source_id: SourceId,
    name: &str,
    version: &str,
) -> CargoResult<()> {
    let Ok(version) = semver::Version::parse(version) else {
        return Ok(());
    };

    // 0.0.z matches 0.0.z only, so there is never a compatible version.
    if version.major == 0 && version.minor == 0 {
        return Ok(());
    }

    let _lock = gctx.acquire_package_cache_lock(CacheLockMode::DownloadExclusive)?;
    let dep = Dependency::parse(name, None, source_id)?;
    let summaries = crate::util::block_on(source.query_vec(&dep, QueryKind::Exact))?;
    let req = version.to_caret_req();
    let has_newer = summaries.iter().any(|s| match s {
        IndexSummary::Candidate(s) => s.version() > &version && req.matches(s.version()),
        _ => false,
    });

    if has_newer {
        return Ok(());
    }

    gctx.shell().print_report(
        &[Level::WARNING
            .secondary_title(format!(
                "no newer version compatible with `{name}@{version}` is available"
            ))
            .element(Level::NOTE.message(format!(
                "resolving a dependency on `{name}@{version}` will fail unless it is already in the lockfile"
            )))
            .element(Level::HELP.message("consider publishing a newer compatible version"))],
        false,
    )
}
