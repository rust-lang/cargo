//! Git operations through the `git` executable.

use std::path::Path;

use cargo_util::ProcessBuilder;
use cargo_util::ProcessError;
use cargo_util::Stdio;
use cargo_util::paths;
use cargo_util_terminal::Verbosity;
use tracing::debug;

use crate::context::ProgressWhen;
use crate::sources::git::utils::GitDatabase;
use crate::sources::git::utils::gix_to_git2_oid;
use crate::sources::git::utils::note_git_config;
use crate::sources::git::utils::note_github_pull_request;
use crate::sources::git::utils::note_ssh_config;
use crate::sources::git::utils::set_checkout_config;
use crate::util::GlobalContext;
use crate::util::errors::CargoResult;
use crate::util::errors::GitCliError;
use crate::util::network;
use crate::workspace::GitReference;

pub(crate) fn git_version() -> Option<GitVersion> {
    #[tracing::instrument(skip_all)]
    fn git_version() -> Option<GitVersion> {
        use std::process::Stdio;

        let output = std::process::Command::new("git")
            .arg("--version")
            .stdin(Stdio::null())
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let Ok(stdout) = String::from_utf8(output.stdout) else {
            return None;
        };
        // All else fails, we can at least report the lowest common denominator of what we support
        let default_version = GitVersion {
            major: 2,
            minor: 0,
            patch: 0,
        };
        Some(GitVersion::from_version_stdout(&stdout).unwrap_or(default_version))
    }

    static CACHE: std::sync::OnceLock<Option<GitVersion>> = std::sync::OnceLock::new();
    *CACHE.get_or_init(git_version)
}

const GIT_NOT_AVAILABLE: &str = "`git` is not available
help: to still use `git` for fetching, please install it
help: to use Cargo's native git support, re-try with `net.git-fetch-with-cli = false`
https://doc.rust-lang.org/cargo/reference/config.html#netgit-fetch-with-cli";

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[allow(unused)]
pub(crate) struct GitVersion {
    major: usize,
    minor: usize,
    patch: usize,
}

impl GitVersion {
    fn from_version_stdout(stdout: &str) -> Result<Self, anyhow::Error> {
        // See https://github.com/git/git/blob/f78ce2f7b6df702f93d40b85d6bda92a3f65da79/help.c#L779-L784
        let Some(version) = stdout.strip_prefix("git version ") else {
            anyhow::bail!("unrecognized `git --version` output: {stdout}")
        };
        let (version, _) = version.split_once(" ").unwrap_or((version, ""));
        let (version, _) = version.split_once("\n").unwrap_or((version, ""));
        version.parse()
    }
}

impl std::fmt::Display for GitVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let GitVersion {
            major,
            minor,
            patch,
        } = self;
        write!(f, "{major}.{minor}.{patch}")
    }
}

impl std::str::FromStr for GitVersion {
    type Err = anyhow::Error;

    fn from_str(version: &str) -> Result<Self, Self::Err> {
        let unreleased = "GIT";

        let s = version;
        let (major, s) = s.split_once(".").unwrap_or((s, ""));
        let mut major: usize = major.parse().map_err(|_err| {
            anyhow::format_err!("unrecognized major version `{major}` in `{version}`")
        })?;
        let (minor, s) = s.split_once(".").unwrap_or((s, ""));
        let mut minor: usize = if minor == unreleased {
            0
        } else {
            minor.parse().map_err(|_err| {
                anyhow::format_err!("unrecognized minor version `{minor}` in `{version}`")
            })?
        };
        let (patch, s) = s.split_once(".").unwrap_or((s, ""));
        let mut patch: usize = if patch == unreleased {
            0
        } else {
            patch.parse().map_err(|_err| {
                anyhow::format_err!("unrecognized patch version `{patch}` in `{version}`")
            })?
        };

        let more = s;
        if !more.is_empty() {
            // `more` can be either pre-release or post-release.
            // The difference should be minimal, so be conservative and assume they are pre-release
            if let Some(sub) = patch.checked_sub(1) {
                patch = sub;
            } else if let Some(sub) = minor.checked_sub(1) {
                minor = sub;
            } else if let Some(sub) = major.checked_sub(1) {
                major = sub;
            }
        }

        Ok(Self {
            major,
            minor,
            patch,
        })
    }
}

pub(super) fn should_fetch_with_cli(gctx: &GlobalContext) -> CargoResult<bool> {
    Ok(gctx
        .net_config()?
        .git_fetch_with_cli
        .unwrap_or_else(|| git_version().is_some()))
}

/// Probes a remote for its object format without fetching objects.
pub(super) fn probe_remote_object_format(
    url: &str,
    git_dir: &Path,
) -> CargoResult<git2::ObjectFormat> {
    // With protocol v2, `--branches` makes the server send only branches,
    // not every ref (like GitHub's `refs/pull/*`).
    //
    // Minimum git versions:
    //
    // * Reading SHA-256 refs from a remote: 2.28.0
    //   https://github.com/git/git/commit/12210859da0c16c644dab658d9e1ef671ec28788
    //
    // * `--branches`: 2.46.0, which deprecates `--heads`
    //   https://github.com/git/git/blob/1630431f326e15fcde608827b5ff38422528eb59/Documentation/RelNotes/2.46.0.adoc?plain=1#L81-L82
    //
    // * `--show-object-format`: 2.98.0
    //   https://github.com/git/git/commit/c4d06b44a876f1b59804db5c8e8ed71350f735bc
    let min_version_branches = GitVersion {
        major: 2,
        minor: 46,
        patch: 0,
    };
    let min_version_show_object_format = GitVersion {
        major: 2,
        minor: 98,
        patch: 0,
    };

    let Some(git_version) = git_version() else {
        anyhow::bail!(GIT_NOT_AVAILABLE);
    };

    let branches = if min_version_branches <= git_version {
        "--branches"
    } else {
        "--heads"
    };

    let show_object_format = min_version_show_object_format <= git_version;

    let mut cmd = ProcessBuilder::new("git");
    cmd.arg("ls-remote");

    if show_object_format {
        cmd.arg("--show-object-format");
    }

    cmd.args(&[branches, "--", url])
        .env("GIT_DIR", git_dir)
        .env_remove("GIT_WORK_TREE")
        .cwd(git_dir);

    let output = cmd.exec_with_output()?;

    if show_object_format {
        // Printed as `object-format: <format>` before the refs.
        // <https://git-scm.com/docs/git-ls-remote/2.98.0#Documentation/git-ls-remote.txt---show-object-format>
        let stdout = String::from_utf8_lossy(&output.stdout);
        let format = stdout
            .lines()
            .find_map(|line| line.strip_prefix("object-format: "))
            .map(|format| format.trim());

        return match format {
            Some("sha1") => Ok(git2::ObjectFormat::Sha1),
            Some("sha256") => Ok(git2::ObjectFormat::Sha256),
            Some(format) => {
                anyhow::bail!("unknown object format `{format}` advertised by repository `{url}`")
            }
            None => anyhow::bail!("no object format advertised by repository `{url}`"),
        };
    }

    // From <https://git-scm.com/docs/git-ls-remote/2.98.0#_output>
    //
    // ```
    // The output is in the format:
    //
    // <oid> TAB <ref> LF
    // ```
    let id = output
        .stdout
        .split(|&b| b == b'\t')
        .next()
        .unwrap_or_default();
    let Some(oid) = std::str::from_utf8(id)
        .ok()
        .and_then(super::utils::rev_to_oid)
    else {
        anyhow::bail!("no valid ref advertised by repository `{url}`")
    };

    Ok(gix_to_git2_oid(oid)?.object_format())
}

/// Attempts to use `git` CLI installed on the system to fetch a repository,
/// when the config value [`net.git-fetch-with-cli`][1] is set.
///
/// Unfortunately `libgit2` is notably lacking in the realm of authentication
/// when compared to the `git` command line. As a result, allow an escape
/// hatch for users that would prefer to use `git`-the-CLI for fetching
/// repositories instead of `libgit2`-the-library. This should make more
/// flavors of authentication possible while also still giving us all the
/// speed and portability of using `libgit2`.
///
/// [1]: https://doc.rust-lang.org/nightly/cargo/reference/config.html#netgit-fetch-with-cli
#[tracing::instrument(skip(repo, gctx))]
pub(crate) fn fetch_with_cli(
    repo: &git2::Repository,
    url: &str,
    refspecs: &[String],
    tags: bool,
    shallow: gix::remote::fetch::Shallow,
    gctx: &GlobalContext,
) -> CargoResult<()> {
    debug!(target: "git-fetch", backend = "git-cli");

    let Some(git_version) = git_version() else {
        anyhow::bail!(GIT_NOT_AVAILABLE);
    };

    // https://github.com/git/git/blob/1630431f326e15fcde608827b5ff38422528eb59/Documentation/RelNotes/2.29.0.adoc?plain=1#L158-L159
    let min_version_sha256 = GitVersion {
        major: 2,
        minor: 29,
        patch: 0,
    };
    if repo.object_format() == git2::ObjectFormat::Sha256 && git_version < min_version_sha256 {
        anyhow::bail!(
            "`git` {git_version} cannot fetch SHA-256 repositories
help: upgrade `git` to 2.29 or newer"
        );
    }

    let mut cmd = ProcessBuilder::new("git");
    // Avoid potential for unused work that may also hang (#15775)
    cmd.arg("-c").arg("core.fsmonitor=false");
    // Avoid warnings with `--no-show-forced-updates`
    cmd.arg("-c").arg("advice.fetchShowForcedUpdates=false");

    // The implicit gc from `git fetch` is redundant
    // as we run `maybe_gc_repo` unconditionally for all git backend before fetch.
    cmd.arg("-c").arg("maintenance.auto=false");
    cmd.arg("-c").arg("gc.auto=0");

    // Have 429's retried in git, where supported
    let max_retries = gctx
        .net_config()?
        .retry
        .unwrap_or(network::retry::MAX_RETRY_DEFAULT);
    cmd.arg("-c").arg(format!("http.maxRetries={max_retries}"));
    cmd.arg("-c").arg("http.retryAfter=1"); // `network::retry` has a growing value starting with 500ms, so choosing 1s
    cmd.arg("-c").arg(format!(
        "http.maxRetryTime={}",
        network::retry::MAX_RETRY_SLEEP_S
    ));

    cmd.arg("fetch");
    if tags {
        cmd.arg("--tags");
    } else {
        cmd.arg("--no-tags");
    }
    if let gix::remote::fetch::Shallow::DepthAtRemote(depth) = shallow {
        let depth = 0i32.saturating_add_unsigned(depth.get());
        cmd.arg(format!("--depth={depth}"));
    }

    if gctx.shell().verbosity() == Verbosity::Verbose {
        cmd.arg("--verbose");
    } else if git_cli_progress(gctx) {
        cmd.arg("--progress");
        // https://github.com/git/git/blob/1630431f326e15fcde608827b5ff38422528eb59/Documentation/RelNotes/2.41.0.adoc?plain=1#L113-L114
        let min_version_porcelain = GitVersion {
            major: 2,
            minor: 41,
            patch: 0,
        };
        if min_version_porcelain <= git_version {
            // Move ref update status to `stdout` and silence it
            cmd.arg("--porcelain").stdout(Stdio::Null);
        }
    } else {
        cmd.arg("--quiet");
    }

    // https://github.com/git/git/blob/1630431f326e15fcde608827b5ff38422528eb59/Documentation/RelNotes/2.23.0.adoc?plain=1#L56-L59
    let min_version_no_show_forced_update = GitVersion {
        major: 2,
        minor: 23,
        patch: 0,
    };
    if min_version_no_show_forced_update <= git_version {
        // skip unneeded expensive calculations
        cmd.arg("--no-show-forced-updates");
    }

    cmd.arg("--force") // handle force pushes
        .arg("--update-head-ok") // see discussion in #2078
        .arg("--recurse-submodules=no") // we handle this, incompatible with `--porcelain`
        .arg(url)
        .args(refspecs)
        // If cargo is run by git (for example, the `exec` command in `git
        // rebase`), the GIT_DIR is set by git and will point to the wrong
        // location. This makes sure GIT_DIR is always the repository path.
        .env("GIT_DIR", repo.path())
        // The reset of these may not be necessary, but I'm including them
        // just to be extra paranoid and avoid any issues.
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .cwd(repo.path());
    gctx.shell()
        .verbose(|s| s.status("Running", &cmd.to_string()))?;
    // https://github.com/git/git/blob/1630431f326e15fcde608827b5ff38422528eb59/Documentation/RelNotes/2.54.0.adoc?plain=1#L107
    let min_version_max_retries = GitVersion {
        major: 2,
        minor: 54,
        patch: 0,
    };
    let mut object_format_checked = false;
    network::retry::with_retry(gctx, || {
        cmd.exec().map_err(|_error| {
            let mut spurious = git_version < min_version_max_retries;
            // A remote in another object format fails every attempt.
            // Probe remote object format here to avoid accessive retry.
            if spurious && !object_format_checked {
                object_format_checked = true;
                let remote = probe_remote_object_format(url, repo.path());
                spurious = !remote.is_ok_and(|format| format != repo.object_format());
            }
            let pr_hint = note_github_pull_request(url).unwrap_or_default();
            let ssh_config_hint = note_ssh_config(gctx).unwrap_or_default().unwrap_or_default();
            let git_config_hint = note_git_config(gctx).unwrap_or_default().unwrap_or_default();
            let with_depth = if let gix::remote::fetch::Shallow::DepthAtRemote(depth) = shallow {
                format!(" with depth={depth}")
            } else {
                "".to_owned()
            };
            GitCliError::new(anyhow::format_err!("`git fetch` failed for {url}{with_depth}{pr_hint}{ssh_config_hint}{git_config_hint}"))
                .spurious(spurious)
                .workaround(
                    "help: re-try with `net.git-fetch-with-cli = false` to see if it resolves the problem
https://doc.rust-lang.org/cargo/reference/config.html#netgit-fetch-with-cli",
                )
                .into()
        })
    })?;

    Ok(())
}

/// Whether `git` CLI should report progress.
fn git_cli_progress(gctx: &GlobalContext) -> bool {
    let progress_config = gctx.progress_config();
    match progress_config.when {
        ProgressWhen::Always => true,
        ProgressWhen::Never => false,
        ProgressWhen::Auto => {
            // Recreate the same conditions used with `Progress`
            let width = progress_config
                .width
                .or_else(|| gctx.shell().err_width().progress_max_width());
            gctx.shell().progress_supported() && width.is_some()
        }
    }
}

/// Whether to check out git dependencies with `git` CLI.
pub(crate) fn should_checkout_with_cli(gctx: &GlobalContext) -> bool {
    let opt_in = gctx.cli_unstable().git.is_some_and(|git| git.checkout);
    opt_in && git_version().is_some()
}

/// Whether to resolve references with the `git` CLI instead of libgit2.
pub(crate) fn should_resolve_ref_with_cli(gctx: &GlobalContext) -> bool {
    let opt_in = gctx.cli_unstable().git.is_some_and(|git| git.resolve_ref);
    opt_in && git_version().is_some()
}

/// Whether to detect git repos with the `git` CLI.
pub(crate) fn should_detect_repo_with_cli(gctx: &GlobalContext) -> bool {
    let opt_in = gctx.cli_unstable().git.is_some_and(|git| git.vcs_detection);
    opt_in && git_version().is_some()
}

/// Like `in_git_repo_with_libgit2` in `util::vcs`, but with the `git` CLI.`
///
/// Keeps the user's git config, since it decides what's ignored.
pub(crate) fn in_git_repo_with_cli(path: &Path) -> bool {
    let git = |args: &[&str]| {
        let mut cmd = ProcessBuilder::new("git");
        // Skip git's ownership check, as Cargo does for libgit2.
        // git ignores this before 2.38 so other users repos go undetected.
        cmd.arg("-c")
            .arg("safe.directory=*")
            .arg("-c")
            .arg("core.fsmonitor=false")
            .arg("-C")
            .arg(path)
            .args(args);

        // Clear vars git hooks set, so git searches from `path`.
        cmd.env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_COMMON_DIR")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_CEILING_DIRECTORIES");
        cmd.output()
    };

    // Empty when `path` is the repo root.
    let Ok(prefix) = git(&["rev-parse", "--show-prefix"]) else {
        return false;
    };
    if !prefix.status.success() {
        return false;
    }
    if prefix.stdout.trim_ascii().is_empty() {
        return true;
    }

    // Exit 0 means ignored; treat failure as not ignored.
    !git(&["check-ignore", "-q", "--", "."]).is_ok_and(|out| out.status.success())
}

/// Like [`resolve_ref_with_libgit2`] but with the `git` CLI.
///
/// [`resolve_ref_with_libgit2`]: super::libgit2::resolve_ref_with_libgit2
pub(crate) fn resolve_ref_with_cli(
    gitref: &GitReference,
    git_dir: &Path,
) -> CargoResult<gix::ObjectId> {
    debug!(target: "git-resolve-ref", backend = "git-cli");

    let spec = match gitref {
        GitReference::Tag(s) => {
            if !is_valid_ref_name(s) {
                return Err(not_found(gitref));
            }
            format!("refs/remotes/origin/tags/{s}^{{commit}}")
        }
        GitReference::Branch(s) => {
            if !is_valid_ref_name(s) {
                return Err(not_found(gitref));
            }
            format!("refs/remotes/origin/{s}")
        }
        GitReference::DefaultBranch => "refs/remotes/origin/HEAD^{commit}".to_string(),
        GitReference::Rev(s) => {
            if s.starts_with('-') {
                return Err(not_found(gitref));
            }

            format!("{s}^{{}}")
        }
    };

    let mut cmd = local_git_cmd(git_dir, git_version());
    cmd.env("GIT_DIR", git_dir)
        .cwd(git_dir)
        .args(&["rev-parse", "--verify", "--quiet"])
        .arg(&spec);
    let output = cmd.output()?;
    if !output.status.success() {
        if output.stderr.is_empty() {
            return Err(not_found(gitref));
        }

        return Err(ProcessError::new(
            &format!("process didn't exit successfully: {cmd}"),
            Some(output.status),
            Some(&output),
        )
        .into());
    }
    let stdout = std::str::from_utf8(&output.stdout)?.trim();
    super::utils::rev_to_oid(stdout)
        .ok_or_else(|| anyhow::format_err!("unexpected `git rev-parse` output: `{stdout}`"))
}

/// Like [`contains_with_libgit2`] but with the `git` CLI.
///
/// [`contains_with_libgit2`]: super::libgit2::contains_with_libgit2
pub(crate) fn contains_with_cli(git_dir: &Path, oid: gix::ObjectId) -> bool {
    let mut cmd = local_git_cmd(git_dir, git_version());
    cmd.env("GIT_DIR", git_dir)
        .cwd(git_dir)
        .args(&["cat-file", "-e"])
        .arg(oid.to_string());
    cmd.output().is_ok_and(|out| out.status.success())
}

/// Like [`short_id_with_libgit2`] but with the `git` CLI.
///
/// [`short_id_with_libgit2`]: super::libgit2::short_id_with_libgit2
pub(crate) fn short_id_with_cli(git_dir: &Path, rev: gix::ObjectId) -> CargoResult<String> {
    let mut cmd = local_git_cmd(git_dir, git_version());
    cmd.env("GIT_DIR", git_dir)
        .cwd(git_dir)
        .args(&["rev-parse", "--short=7"])
        .arg(rev.to_string());
    let output = cmd.exec_with_output()?;
    Ok(std::str::from_utf8(&output.stdout)?.trim().to_string())
}

/// The error for a reference that doesn't exist, worded as libgit2 words it.
fn not_found(gitref: &GitReference) -> anyhow::Error {
    match gitref {
        GitReference::Tag(s) => {
            anyhow::format_err!("reference 'refs/remotes/origin/tags/{s}' not found")
                .context(format!("failed to find tag `{s}`"))
        }
        GitReference::Branch(s) => {
            anyhow::format_err!("cannot locate remote-tracking branch 'origin/{s}'")
                .context(format!("failed to find branch `{s}`"))
        }
        GitReference::DefaultBranch => {
            anyhow::format_err!("reference 'refs/remotes/origin/HEAD' not found")
        }
        GitReference::Rev(s) => anyhow::format_err!("revspec '{s}' not found"),
    }
}

/// Rejects names git wouldn't allow in a ref (see `git check-ref-format`),
/// so a branch like `main~1` isn't read as revision syntax. libgit2 does
/// the same.
fn is_valid_ref_name(name: &str) -> bool {
    !(name.is_empty()
        || name.starts_with(['/'])
        || name.ends_with(['/', '.'])
        || name.contains("..")
        || name.contains("@{")
        || name.contains("//")
        || name
            .split('/')
            .any(|part| part.starts_with('.') || part.ends_with(".lock"))
        || name.chars().any(|c| {
            c.is_ascii_control() || matches!(c, ' ' | '~' | '^' | ':' | '?' | '*' | '[' | '\\')
        }))
}

/// Like [`checkout_with_libgit2`] but with `git` CLI.
///
/// [`checkout_with_libgit2`]: super::libgit2::checkout_with_libgit2
#[tracing::instrument(skip(database, gctx))]
pub(crate) fn checkout_with_cli(
    into: &Path,
    database: &GitDatabase,
    revision: git2::Oid,
    gctx: &GlobalContext,
) -> CargoResult<git2::Repository> {
    debug!(target: "git-checkout", backend = "git-cli");

    // This is currently implemented as
    //
    // 1. `git init`
    // 2. hardlink git database objects
    // 3. `git checkout --detach`
    //
    // We don't use `git clone --local`
    // because git doesn't hardlink from a shallow database
    // but falls back to a regular clone,
    // and it fetches nothing as our database has no `refs/heads/*`.

    let git_version = git_version();

    let git_dir = into.join(".git");

    let mut init = local_git_cmd(&git_dir, git_version);
    init.args(&["init", "--quiet", "--template="]);

    // https://github.com/git/git/blob/b3d7a52fac39193503a0b6728771d1bf6a161464/Documentation/git-init.txt?plain=1#L51-L54
    let min_version_object_format = GitVersion {
        major: 2,
        minor: 27,
        patch: 0,
    };
    if git_version.is_some_and(|v| min_version_object_format <= v) {
        let format = database.repo().object_format().str();
        init.arg(format!("--object-format={format}"));
    }

    // in v3 reftable will be the new default, so pin in case there is incompatibility
    // https://github.com/git/git/blob/3c2a3fdc388747b9eaf4a4a4f2035c1c9ddb26d0/Documentation/git-init.txt?plain=1#L61-L65
    let min_version_ref_format = GitVersion {
        major: 2,
        minor: 44,
        patch: 0,
    };
    if git_version.is_some_and(|v| min_version_ref_format <= v) {
        init.arg("--ref-format=files");
    }

    init.arg(into);

    gctx.shell()
        .verbose(|s| s.status("Running", &init.to_string()))?;
    init.exec_with_output()?;

    // This is the same as `git clone --local` and libgit2's local clone.
    // https://github.com/git/git/blob/1630431f326e15fcde608827b5ff38422528eb59/Documentation/git-clone.adoc?plain=1#L45-L52
    let db_git_dir = database.repo().path();
    link_or_copy_dir(&db_git_dir.join("objects"), &git_dir.join("objects"))?;
    if database.repo().is_shallow() {
        paths::copy(db_git_dir.join("shallow"), git_dir.join("shallow"))?;
    }

    let repo = git2::Repository::open(into)?;
    set_checkout_config(&repo)?;

    let mut checkout = local_git_cmd(&git_dir, git_version);
    // Be explicit to avoid hitting CVE-2022-24765 (ownership boundary check)
    checkout
        .arg("--git-dir")
        .arg(&git_dir)
        .arg("--work-tree")
        .arg(into);

    checkout.arg("-c").arg("advice.detachedHead=false");

    // https://github.com/git/git/blob/1630431f326e15fcde608827b5ff38422528eb59/Documentation/RelNotes/2.32.0.adoc?plain=1#L191-L192
    let checkout_workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(8);
    checkout
        .arg("-c")
        .arg(format!("checkout.workers={checkout_workers}"));

    checkout.args(&["checkout", "--quiet", "--force", "--detach"]);

    // https://github.com/git/git/blob/1630431f326e15fcde608827b5ff38422528eb59/Documentation/RelNotes/2.7.0.adoc?plain=1#L67-L70
    let min_version_progress = GitVersion {
        major: 2,
        minor: 7,
        patch: 0,
    };
    if git_cli_progress(gctx) && git_version.is_some_and(|v| min_version_progress <= v) {
        checkout.arg("--progress");
    }

    checkout.arg(revision.to_string()).cwd(into);

    gctx.shell()
        .verbose(|s| s.status("Running", &checkout.to_string()))?;

    checkout.exec()?;

    Ok(repo)
}

/// `git` command for isolated local operations in Cargo-managed Git repositories.
///
/// We should ignore user and system configurations as well as all `GIT_` env vars
/// so checkouts don't depend on the host machine.
fn local_git_cmd(git_dir: &Path, git_version: Option<GitVersion>) -> ProcessBuilder {
    // Git for Windows internally translates `/dev/null` to `NUL`
    // (and funny that some versions reject plain `NUL`)
    const NULL_DEVICE: &str = "/dev/null";

    let mut cmd = ProcessBuilder::new("git");

    #[expect(
        clippy::disallowed_methods,
        reason = "isolate git process from inherited environment"
    )]
    for (key, _) in std::env::vars_os() {
        let Some(key) = key.to_str() else {
            continue;
        };

        // `GIT_EXEC_PATH` may be needed to locate git subcommands
        if key.eq_ignore_ascii_case("GIT_EXEC_PATH") {
            continue;
        }

        // ignore case for Windows
        let git_prefix = "GIT_";
        if key
            .get(..git_prefix.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(git_prefix))
        {
            cmd.env_remove(key);
        }
    }

    cmd.arg("-c").arg("core.fsmonitor=false");
    cmd.arg("-c")
        .arg(format!("core.attributesFile={NULL_DEVICE}"));

    cmd.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", NULL_DEVICE);

    // There is no way to skip per-user config until git 2.32.0 added `GIT_CONFIG_GLOBAL`,
    // so hide `$HOME` and `$XDG_CONFIG_HOME` behind a nonexistent path.
    // https://github.com/git/git/blob/1630431f326e15fcde608827b5ff38422528eb59/Documentation/RelNotes/2.32.0.adoc?plain=1#L88-L93
    let min_version_config_global = GitVersion {
        major: 2,
        minor: 32,
        patch: 0,
    };
    if !git_version.is_some_and(|v| min_version_config_global <= v) {
        let no_home = git_dir.join("cargo-no-home");
        cmd.env("HOME", &no_home).env("XDG_CONFIG_HOME", &no_home);
    }

    cmd
}

/// Recursively hardlinks files from `src` into `dst`,
/// falling back to copying (e.g. across filesystems).
fn link_or_copy_dir(src: &Path, dst: &Path) -> CargoResult<()> {
    for entry in walkdir::WalkDir::new(src) {
        let entry = entry?;
        let rel = entry.path().strip_prefix(src).expect("walked from src");
        let target = dst.join(rel);
        if entry.file_type().is_dir() {
            paths::create_dir_all(&target)?;
        } else if std::fs::hard_link(entry.path(), &target).is_err() {
            paths::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn git_version_empty() {
        let input = "";
        GitVersion::from_version_stdout(input).unwrap_err();
    }

    #[test]
    fn git_version_version() {
        let input = "git version 2.19.0";
        let actual = GitVersion::from_version_stdout(input).unwrap();
        let expected = GitVersion {
            major: 2,
            minor: 19,
            patch: 0,
        };
        assert_eq!(actual, expected);
    }

    #[test]
    fn git_version_version_nl() {
        let input = "git version 2.19.0\n";
        let actual = GitVersion::from_version_stdout(input).unwrap();
        let expected = GitVersion {
            major: 2,
            minor: 19,
            patch: 0,
        };
        assert_eq!(actual, expected);
    }

    #[test]
    fn git_version_version_platform() {
        let input = "git version 2.19.0 (Apple Git-117)";
        let actual = GitVersion::from_version_stdout(input).unwrap();
        let expected = GitVersion {
            major: 2,
            minor: 19,
            patch: 0,
        };
        assert_eq!(actual, expected);
    }

    #[test]
    fn git_version_version_vendor() {
        let input = "git version 2.19.0.windows.1";
        let actual = GitVersion::from_version_stdout(input).unwrap();
        let expected = GitVersion {
            major: 2,
            minor: 18,
            patch: 0,
        };
        assert_eq!(actual, expected);
    }

    #[test]
    fn git_version_version_rc() {
        let input = "git version 2.19.0.rc0";
        let actual = GitVersion::from_version_stdout(input).unwrap();
        let expected = GitVersion {
            major: 2,
            minor: 18,
            patch: 0,
        };
        assert_eq!(actual, expected);
    }

    #[test]
    fn git_version_version_unreleased() {
        let input = "git version 2.55.GIT";
        let actual = GitVersion::from_version_stdout(input).unwrap();
        let expected = GitVersion {
            major: 2,
            minor: 55,
            patch: 0,
        };
        assert_eq!(actual, expected);
    }

    #[test]
    fn ref_names_follow_check_ref_format() {
        let valid = [
            "main",
            "feature/x",
            "-leading-dash",
            "v1.0",
            "a@b",
            "@",
            "foo.lockx",
        ];
        let invalid = [
            "",
            "main~1",
            "main^",
            "main:file",
            "a b",
            "a?",
            "a*",
            "a[",
            "a\\b",
            "a..b",
            "a@{1}",
            "a//b",
            "/a",
            "a/",
            "a.",
            ".a",
            "a/.b",
            "a.lock",
            "a/b.lock/c",
            "a\tb",
        ];

        for name in valid {
            assert!(is_valid_ref_name(name), "{name:?} should be valid");
        }
        for name in invalid {
            assert!(!is_valid_ref_name(name), "{name:?} should be invalid");
        }
    }
}
