//! Utilities for handling git repositories, mainly around
//! authentication/cloning.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::str;

use anyhow::{Context as _, anyhow};
use cargo_util::paths;
use http::{Request, StatusCode};
use tracing::debug;
use url::Url;

use crate::sources::git::cli::checkout_with_cli;
use crate::sources::git::cli::contains_with_cli;
use crate::sources::git::cli::fetch_with_cli;
use crate::sources::git::cli::git_version;
use crate::sources::git::cli::resolve_ref_with_cli;
use crate::sources::git::cli::short_id_with_cli;
use crate::sources::git::cli::should_checkout_with_cli;
use crate::sources::git::cli::should_fetch_with_cli;
use crate::sources::git::cli::should_resolve_ref_with_cli;
use crate::sources::git::fetch::RemoteKind;
use crate::sources::git::libgit2::checkout_with_libgit2;
use crate::sources::git::libgit2::contains_with_libgit2;
use crate::sources::git::libgit2::fetch_with_libgit2;
use crate::sources::git::libgit2::resolve_ref_with_libgit2;
use crate::sources::git::libgit2::short_id_with_libgit2;
use crate::sources::git::oxide::fetch_with_gitoxide;
use crate::sources::git::source::GitSource;
use crate::sources::source::Source as _;
use crate::util::GlobalContext;
use crate::util::IntoUrl;
use crate::util::errors::CargoResult;
use crate::util::errors::GitCliError;
use crate::workspace::{GitReference, SourceId};

/// A file indicates that if present, `git reset` has been done and a repo
/// checkout is ready to go. See [`CheckoutGuard`] for why we need this.
const CHECKOUT_READY_LOCK: &str = ".cargo-ok";

/// A remote repository. It gets cloned into a local [`GitDatabase`].
#[derive(PartialEq, Clone, Debug)]
pub struct GitRemote {
    /// URL to a remote repository.
    ///
    /// This may differ from the [`SourceId`] URL when the original URL
    /// can't be represented as a WHATWG [`Url`], for example SCP-like URLs.
    /// See <https://github.com/rust-lang/cargo/issues/16740>.
    url: String,
}

/// A local clone of a remote repository's database. Multiple [`GitCheckout`]s
/// can be cloned from a single [`GitDatabase`].
pub struct GitDatabase {
    /// The remote repository where this database is fetched from.
    remote: GitRemote,
    /// Path to the root of the underlying Git repository on the local filesystem.
    path: PathBuf,
    /// Underlying Git repository instance for this database.
    repo: git2::Repository,
}

/// A local checkout of a particular revision from a [`GitDatabase`].
pub struct GitCheckout<'a> {
    /// The git database where this checkout is cloned from.
    database: &'a GitDatabase,
    /// Path to the root of the underlying Git repository on the local filesystem.
    path: PathBuf,
    /// The git revision this checkout is for.
    revision: git2::Oid,
    /// Underlying Git repository instance for this checkout.
    repo: git2::Repository,
}

impl GitRemote {
    /// Creates an instance for a remote repository URL.
    pub fn new(url: &Url) -> GitRemote {
        GitRemote {
            url: url.as_str().to_owned(),
        }
    }

    /// Creates an instance with an URL that may not be a valid WHATWG URL.
    ///
    /// This is needed because [`SourceId`] hasn't yet supported SCP-like URLs.
    pub(super) fn new_from_str(url: String) -> GitRemote {
        GitRemote { url }
    }

    /// Gets the remote repository URL.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Fetches and checkouts to a reference or a revision from this remote
    /// into a local path.
    ///
    /// This ensures that it gets the up-to-date commit when a named reference
    /// is given (tag, branch, refs/*). Thus, network connection is involved.
    ///
    /// If we have a previous instance of [`GitDatabase`] then fetch into that
    /// if we can. If that can successfully load our revision then we've
    /// populated the database with the latest version of `reference`, so
    /// return that database and the rev we resolve to.
    pub fn checkout(
        &self,
        into: &Path,
        db: Option<GitDatabase>,
        manifest_reference: &GitReference,
        reference: &GitReference,
        object_format: git2::ObjectFormat,
        gctx: &GlobalContext,
    ) -> CargoResult<(GitDatabase, gix::ObjectId)> {
        if let Some(mut db) = db {
            fetch(
                &mut db.repo,
                self.url(),
                manifest_reference,
                reference,
                gctx,
                RemoteKind::GitDependency,
            )
            .with_context(|| format!("failed to fetch into: {}", into.display()))?;

            if let Ok(rev) = resolve_ref(reference, &db.repo, gctx) {
                return Ok((db, rev));
            }
        }

        // Otherwise start from scratch to handle corrupt git repositories.
        // After our fetch (which is interpreted as a clone now) we do the same
        // resolution to figure out what we cloned.
        if into.exists() {
            paths::remove_dir_all(into)?;
        }
        paths::create_dir_all(into)?;
        let mut repo = init(into, true, object_format)?;
        fetch(
            &mut repo,
            self.url(),
            manifest_reference,
            reference,
            gctx,
            RemoteKind::GitDependency,
        )
        .with_context(|| format!("failed to clone into: {}", into.display()))?;
        let rev = resolve_ref(reference, &repo, gctx)?;

        Ok((
            GitDatabase {
                remote: self.clone(),
                path: into.to_path_buf(),
                repo,
            },
            rev,
        ))
    }

    /// Creates a [`GitDatabase`] of this remote at `db_path`.
    pub fn db_at(&self, db_path: &Path) -> CargoResult<GitDatabase> {
        let repo = git2::Repository::open(db_path)?;
        Ok(GitDatabase {
            remote: self.clone(),
            path: db_path.to_path_buf(),
            repo,
        })
    }
}

impl GitDatabase {
    /// Path to the root of the underlying Git repository on the local filesystem.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Underlying Git repository instance for this database.
    pub(crate) fn repo(&self) -> &git2::Repository {
        &self.repo
    }

    /// Checkouts to a revision at `dest`ination from this database.
    #[tracing::instrument(skip(self, gctx))]
    pub fn copy_to(
        &self,
        rev: gix::ObjectId,
        dest: &Path,
        gctx: &GlobalContext,
        quiet: bool,
    ) -> CargoResult<GitCheckout<'_>> {
        let rev = gix_to_git2_oid(rev)?;
        // If the existing checkout exists, and it is fresh, use it.
        // A non-fresh checkout can happen if the checkout operation was
        // interrupted. In that case, the checkout gets deleted and a new
        // clone is created.
        let checkout = match git2::Repository::open(dest)
            .ok()
            .map(|repo| GitCheckout::new(self, rev, repo))
            .filter(|co| co.is_fresh())
        {
            Some(co) => co,
            None => {
                let (checkout, guard) = GitCheckout::clone_into(dest, self, rev, gctx)?;
                checkout.update_submodules(gctx, quiet)?;
                guard.mark_ok()?;
                checkout
            }
        };

        Ok(checkout)
    }

    /// Get a short OID for a `revision`, 7 chars or more if ambiguous.
    ///
    /// Like [`git2::Object::short_id`]
    /// but ignores the user's `core.abbrev` git config.
    pub fn to_short_id(&self, rev: gix::ObjectId, gctx: &GlobalContext) -> CargoResult<String> {
        if should_resolve_ref_with_cli(gctx) {
            short_id_with_cli(self.repo.path(), rev)
        } else {
            short_id_with_libgit2(&self.repo, rev)
        }
    }

    /// Checks if the database contains the object of this `oid`..
    pub fn contains(&self, oid: gix::ObjectId, gctx: &GlobalContext) -> bool {
        if should_resolve_ref_with_cli(gctx) {
            contains_with_cli(self.repo.path(), oid)
        } else {
            contains_with_libgit2(&self.repo, oid)
        }
    }

    /// Gets the object format for this database.
    pub fn object_format(&self) -> git2::ObjectFormat {
        self.repo.object_format()
    }

    /// [`resolve_ref`]s this reference with this database.
    pub fn resolve(&self, r: &GitReference, gctx: &GlobalContext) -> CargoResult<gix::ObjectId> {
        resolve_ref(r, &self.repo, gctx)
    }
}

/// Resolves [`GitReference`] to an object ID with objects the `repo` currently has.
pub fn resolve_ref(
    gitref: &GitReference,
    repo: &git2::Repository,
    gctx: &GlobalContext,
) -> CargoResult<gix::ObjectId> {
    if should_resolve_ref_with_cli(gctx) {
        resolve_ref_with_cli(gitref, repo.path())
    } else {
        resolve_ref_with_libgit2(gitref, repo)
    }
}

impl<'a> GitCheckout<'a> {
    /// Creates an instance of [`GitCheckout`]. This doesn't imply the checkout
    /// is done. Use [`GitCheckout::is_fresh`] to check.
    ///
    /// * The `database` is where this checkout is from.
    /// * The `repo` will be the checked out Git repository.
    fn new(
        database: &'a GitDatabase,
        revision: git2::Oid,
        repo: git2::Repository,
    ) -> GitCheckout<'a> {
        let path = repo.workdir().unwrap_or_else(|| repo.path());
        GitCheckout {
            database,
            path: path.to_path_buf(),
            revision,
            repo,
        }
    }

    /// Gets the remote repository URL.
    fn remote_url(&self) -> &str {
        self.database.remote.url()
    }

    /// Clone a repo for a `revision` into a local path from a `database`.
    /// This is a filesystem-to-filesystem clone.
    fn clone_into(
        into: &Path,
        database: &'a GitDatabase,
        revision: git2::Oid,
        gctx: &GlobalContext,
    ) -> CargoResult<(GitCheckout<'a>, CheckoutGuard)> {
        let dirname = into.parent().unwrap();
        paths::create_dir_all(&dirname)?;
        if into.exists() {
            paths::remove_dir_all(into)?;
        }

        let repo = if should_checkout_with_cli(gctx) {
            checkout_with_cli(into, database, revision, gctx).map_err(|err| {
                GitCliError::new(err.context(format!(
                    "failed to check out `{revision}` into `{}`",
                    into.display()
                )))
                .workaround(
                    "help: re-try without `-Zgit` to check out with the built-in git support
note: please report this at <https://github.com/rust-lang/cargo/issues/17758>",
                )
            })?
        } else {
            checkout_with_libgit2(into, database, revision, gctx)?
        };
        let checkout = GitCheckout::new(database, revision, repo);
        let guard = CheckoutGuard::guard(&checkout.path);
        Ok((checkout, guard))
    }

    /// Checks if the `HEAD` of this checkout points to the expected revision.
    fn is_fresh(&self) -> bool {
        match self.repo.revparse_single("HEAD") {
            Ok(ref head) if head.id() == self.revision => {
                // See `CheckoutGuard` for why we check this
                self.path.join(CHECKOUT_READY_LOCK).exists()
            }
            _ => false,
        }
    }

    /// Like `git submodule update --recursive` but for this git checkout.
    ///
    /// This function respects `submodule.<name>.update = none`[^1] git config.
    /// Submodules set to `none` won't be fetched.
    ///
    /// [^1]: <https://git-scm.com/docs/git-submodule#Documentation/git-submodule.txt-none>
    fn update_submodules(&self, gctx: &GlobalContext, quiet: bool) -> CargoResult<()> {
        return update_submodules(&self.repo, gctx, quiet, self.remote_url());

        /// Recursive helper for [`GitCheckout::update_submodules`].
        fn update_submodules(
            repo: &git2::Repository,
            gctx: &GlobalContext,
            quiet: bool,
            parent_remote_url: &str,
        ) -> CargoResult<()> {
            debug!("update submodules for: {:?}", repo.workdir().unwrap());

            for mut child in repo.submodules()? {
                update_submodule(repo, &mut child, gctx, quiet, parent_remote_url).with_context(
                    || {
                        format!(
                            "failed to update submodule `{}`",
                            child.name().unwrap_or("")
                        )
                    },
                )?;
            }
            Ok(())
        }

        /// Update a single Git submodule, and recurse into its submodules.
        fn update_submodule(
            parent: &git2::Repository,
            child: &mut git2::Submodule<'_>,
            gctx: &GlobalContext,
            quiet: bool,
            parent_remote_url: &str,
        ) -> CargoResult<()> {
            child.init(false)?;

            let child_url_str = child
                .url()
                .with_context(|| {
                    format!("failed to update submodule `{}`", child.path().display())
                })?
                .ok_or_else(|| {
                    anyhow::format_err!(
                        "unable to update submodule `{}` without a path",
                        child.name().unwrap_or("")
                    )
                })?;

            // Skip the submodule if the config says not to update it.
            if child.update_strategy() == git2::SubmoduleUpdate::None {
                gctx.shell().status(
                    "Skipping",
                    format!(
                        "git submodule `{}` due to update strategy in .gitmodules",
                        child_url_str
                    ),
                )?;
                return Ok(());
            }

            let child_remote_url = absolute_submodule_url(parent_remote_url, child_url_str)?;

            // A submodule which is listed in .gitmodules but not actually
            // checked out will not have a head id, so we should ignore it.
            let Some(head) = child.head_id() else {
                return Ok(());
            };

            // If the submodule hasn't been checked out yet, we need to
            // clone it. If it has been checked out and the head is the same
            // as the submodule's head, then we can skip an update and keep
            // recursing.
            let head_and_repo = child.open().and_then(|repo| {
                let target = repo.head()?.target();
                Ok((target, repo))
            });
            let repo = match head_and_repo {
                Ok((head, repo)) => {
                    if child.head_id() == head {
                        return update_submodules(&repo, gctx, quiet, &child_remote_url);
                    }
                    repo
                }
                Err(..) => {
                    let path = parent.workdir().unwrap().join(child.path());
                    let _ = paths::remove_dir_all(&path);
                    // Inherit the parent repo's object format.
                    // Git does not support mixed-format submodules as of Git 2.54.
                    // https://github.com/git/git/blob/94f057755b7941b321fd11fec1b2e3ca5313a4e0/object-file.c#L1747
                    init(&path, false, head.object_format())?
                }
            };
            // Fetch submodule database and checkout to target revision
            let reference = GitReference::Rev(head.to_string());

            // SCP-like URL is not a WHATWG Standard URL.
            // `url` crate can't parse SCP-like URLs.
            // We convert to `ssh://` for SourceId,
            // but preserve the original URL for fetch to maintain correct semantics
            // See <https://github.com/rust-lang/cargo/issues/16740>
            let (source_url, fetch_url) = match child_remote_url.as_ref().into_url() {
                Ok(url) => (url, None),
                Err(_) => {
                    let ssh_url = scp_to_ssh(&child_remote_url)
                        .ok_or_else(|| anyhow::format_err!("invalid url `{child_remote_url}`"))?
                        .as_str()
                        .into_url()?;
                    (ssh_url, Some(child_remote_url.into_owned()))
                }
            };

            // GitSource created from SourceId without git precise will result to
            // locked_rev being Deferred and fetch_db always try to fetch if online
            let source_id =
                SourceId::for_git(&source_url, reference)?.with_git_precise(Some(head.to_string()));

            let mut source = match &fetch_url {
                Some(url) => GitSource::new_for_submodule(source_id, url.to_owned(), gctx)?,
                None => GitSource::new(source_id, gctx)?,
            };
            source.set_quiet(quiet);

            let (db, actual_rev) = source.fetch_db(true).with_context(|| {
                let name = child.name().unwrap_or("");
                let url = fetch_url.unwrap_or_else(|| source_url.to_string());
                format!("failed to fetch submodule `{name}` from {url}")
            })?;
            db.copy_to(actual_rev, repo.workdir().unwrap(), gctx, quiet)?;
            Ok(())
        }
    }
}

/// Guards against interrupted checkouts.
///
/// If we're interrupted while checking out (e.g., we die
/// because of a signal) Cargo needs to be sure to try to check out this
/// repo again on the next go-round.
///
/// To enable this we have a dummy file in our checkout, [`.cargo-ok`],
/// which if present means that the repo has been successfully checked out and is
/// ready to go. Hence the guard makes sure this file *doesn't* exist,
/// and the caller has an option to perform additional operations
/// (e.g. submodule update) before marking the check-out as ready.
///
/// [`.cargo-ok`]: CHECKOUT_READY_LOCK
#[must_use]
struct CheckoutGuard {
    ok_file: PathBuf,
}

impl CheckoutGuard {
    fn guard(path: &Path) -> Self {
        let ok_file = path.join(CHECKOUT_READY_LOCK);
        let _ = paths::remove_file(&ok_file);
        Self { ok_file }
    }

    fn mark_ok(self) -> CargoResult<()> {
        let _ = paths::create(self.ok_file)?;
        Ok(())
    }
}

/// Configures the repository of a fresh checkout before files are checked out.
pub(crate) fn set_checkout_config(repo: &git2::Repository) -> CargoResult<()> {
    if let Ok(mut git_config) = repo.config() {
        // Ensure git won't mess with newlines when we vendor.
        git_config.set_bool("core.autocrlf", false)?;
        // Allow checking out paths longer than `MAX_PATH` on Windows.
        git_config.set_bool("core.longpaths", true)?;
    }
    Ok(())
}

/// Constructs an absolute URL for a child submodule URL with its parent base URL.
///
/// Git only assumes a submodule URL is a relative path if it starts with `./`
/// or `../` [^1]. To fetch the correct repo, we need to construct an absolute
/// submodule URL.
///
/// At this moment it comes with some limitations:
///
/// * GitHub doesn't accept non-normalized URLs with relative paths.
///   (`ssh://git@github.com/rust-lang/cargo.git/relative/..` is invalid)
/// * `url` crate cannot parse SCP-like URLs.
///   (`git@github.com:rust-lang/cargo.git` is not a valid WHATWG URL)
///
/// To overcome these, this patch always tries [`Url::parse`] first to normalize
/// the path. If it couldn't, append the relative path and/or convert SCP-like URLs
/// to ssh:// format as the last resorts and pray the remote git service supports
/// non-normalized URLs.
///
/// See also rust-lang/cargo#12404 and rust-lang/cargo#12295.
///
/// [^1]: <https://git-scm.com/docs/git-submodule>
fn absolute_submodule_url<'s>(base_url: &str, submodule_url: &'s str) -> CargoResult<Cow<'s, str>> {
    let absolute_url = if ["./", "../"].iter().any(|p| submodule_url.starts_with(p)) {
        match Url::parse(base_url) {
            Ok(mut base_url) => {
                let path = base_url.path();
                if !path.ends_with('/') {
                    base_url.set_path(&format!("{path}/"));
                }
                let absolute_url = base_url.join(submodule_url).with_context(|| {
                    format!(
                        "failed to parse relative child submodule url `{submodule_url}` \
                        using parent base url `{base_url}`"
                    )
                })?;
                Cow::from(absolute_url.to_string())
            }
            Err(_) => {
                let mut absolute_url = base_url.to_string();
                if !absolute_url.ends_with('/') {
                    absolute_url.push('/');
                }
                absolute_url.push_str(submodule_url);
                Cow::from(absolute_url)
            }
        }
    } else {
        Cow::from(submodule_url)
    };

    Ok(absolute_url)
}

/// Converts an SCP-like URL to `ssh://` format for cache/SourceId identity, not fetching.
fn scp_to_ssh(url: &str) -> Option<String> {
    let gix_url = gix::url::parse(gix::bstr::BStr::new(url.as_bytes())).ok()?;
    if gix_url.serialize_alternative_form && gix_url.scheme == gix::url::Scheme::Ssh {
        Some(ssh_url_for_source_id(gix_url))
    } else {
        None
    }
}

/// Serializes an SSH URL as a WHATWG URL for [`SourceId`] and cache identity.
///
/// gix preserves relative SCP paths because `host:repo` and `ssh://host/repo`
/// fetch different repositories. SourceId cannot represent SCP syntax, so make
/// the path absolute here and retain the original URL for fetching. Tilde paths
/// already have a lossless `ssh://` form and need no adjustment.
pub(super) fn ssh_url_for_source_id(mut url: gix::Url) -> String {
    url.serialize_alternative_form = false;
    if !url.path.starts_with(b"/") && !url.path.starts_with(b"~") {
        url.path.insert(0, b'/');
    }
    url.to_bstring().to_string()
}

/// Attempts to fetch the given git `reference` for a Git repository.
///
/// This is the main entry for git clone/fetch. It does the followings:
///
/// * Turns [`GitReference`] into refspecs accordingly.
/// * Dispatches `git fetch` using libgit2, gitoxide, or git CLI.
///
/// The `remote_url` argument is the git remote URL where we want to fetch from.
///
/// The `remote_kind` argument is a thing for [`-Zgitoxide`] shallow clones
/// at this time. It could be extended when libgit2 supports shallow clones.
///
/// [`-Zgitoxide`]: https://doc.rust-lang.org/nightly/cargo/reference/unstable.html#gitoxide
#[tracing::instrument(skip_all)]
pub fn fetch(
    repo: &mut git2::Repository,
    remote_url: &str,
    manifest_reference: &GitReference,
    locked_reference: &GitReference,
    gctx: &GlobalContext,
    remote_kind: RemoteKind,
) -> CargoResult<()> {
    if let Some(offline_flag) = gctx.offline_flag() {
        anyhow::bail!(
            "attempting to update a git repository, but {offline_flag} \
             was specified"
        )
    }

    let shallow = remote_kind.to_shallow_setting(repo.is_shallow(), gctx);

    // Flag to keep track if the rev is a full commit hash
    let mut fast_path_rev: bool = false;

    let oid_to_fetch = match github_fast_path(repo, remote_url, locked_reference, gctx) {
        Ok(FastPathRev::UpToDate) => return Ok(()),
        Ok(FastPathRev::NeedsFetch(rev)) => Some(rev),
        Ok(FastPathRev::Indeterminate) => None,
        Err(e) => {
            debug!("failed to check github {:?}", e);
            None
        }
    };

    maybe_gc_repo(repo, gctx)?;

    clean_repo_temp_files(repo);

    // Translate the reference desired here into an actual list of refspecs
    // which need to get fetched. Additionally record if we're fetching tags.
    let mut refspecs = Vec::new();
    let mut tags = false;
    // The `+` symbol on the refspec means to allow a forced (fast-forward)
    // update which is needed if there is ever a force push that requires a
    // fast-forward.
    match locked_reference {
        // For branches and tags we can fetch simply one reference and copy it
        // locally, no need to fetch other branches/tags.
        GitReference::Branch(b) => {
            refspecs.push(format!("+refs/heads/{0}:refs/remotes/origin/{0}", b));
        }

        GitReference::Tag(t) => {
            refspecs.push(format!("+refs/tags/{0}:refs/remotes/origin/tags/{0}", t));
        }

        GitReference::DefaultBranch => {
            refspecs.push(String::from("+HEAD:refs/remotes/origin/HEAD"));
        }

        GitReference::Rev(rev) => {
            if rev.starts_with("refs/") {
                refspecs.push(format!("+{0}:{0}", rev));
            } else if let Some(oid_to_fetch) = oid_to_fetch {
                fast_path_rev = true;
                refspecs.push(format!("+{0}:refs/commit/{0}", oid_to_fetch));
            } else if !matches!(shallow, gix::remote::fetch::Shallow::NoChange)
                && rev_to_oid(rev).is_some()
            {
                // There is a specific commit to fetch and we will do so in shallow-mode only
                // to not disturb the previous logic.
                // Note that with typical settings for shallowing, we will just fetch a single `rev`
                // as single commit.
                // The reason we write to `refs/remotes/origin/HEAD` is that it's of special significance
                // when during `GitReference::resolve()`, but otherwise it shouldn't matter.
                refspecs.push(format!("+{0}:refs/remotes/origin/HEAD", rev));
            } else if let GitReference::Rev(rev) = manifest_reference
                && rev.starts_with("refs/")
            {
                // If the lockfile has a commit. we can't directly fetch it (unless we're talking
                // to GitHub), so we fetch the ref associated with it from the manifest.
                refspecs.push(format!("+{0}:{0}", rev));
            } else {
                // We don't know what the rev will point to. To handle this
                // situation we fetch all branches and tags, and then we pray
                // it's somewhere in there.
                refspecs.push(String::from("+refs/heads/*:refs/remotes/origin/*"));
                refspecs.push(String::from("+HEAD:refs/remotes/origin/HEAD"));
                tags = true;
            }
        }
    }

    debug!("doing a fetch for {remote_url}");
    let result = if should_fetch_with_cli(gctx)? {
        fetch_with_cli(repo, remote_url, &refspecs, tags, shallow, gctx)
    } else {
        if gctx.net_config()?.git_fetch_with_cli.is_none() && git_version().is_none() {
            gctx.shell().warn(
                "no compatible `git` found
note: this may become a hard error in the future, see <https://github.com/rust-lang/cargo/issues/17227>
help: to still use `git` for fetching, install it
help: to use builtin native git support, re-try with `net.git-fetch-with-cli = false`
https://doc.rust-lang.org/cargo/reference/config.html#netgit-fetch-with-cli"
            )?;
        }
        if gctx.cli_unstable().gitoxide.map_or(false, |git| git.fetch) {
            fetch_with_gitoxide(repo, remote_url, refspecs, tags, shallow, gctx)
        } else {
            fetch_with_libgit2(repo, remote_url, refspecs, tags, shallow, gctx)
        }
    };

    if fast_path_rev {
        if let Some(oid) = oid_to_fetch {
            return result.with_context(|| format!("revision {} not found", oid));
        }
    }
    result
}

/// Attempts to `git gc` a repository.
///
/// Cargo has a bunch of long-lived git repositories in its global cache and
/// some, like the index, are updated very frequently. Right now each update
/// creates a new "pack file" inside the git database, and over time this can
/// cause bad performance and bad current behavior in libgit2.
///
/// One pathological use case today is where libgit2 opens hundreds of file
/// descriptors, getting us dangerously close to blowing out the OS limits of
/// how many fds we can have open. This is detailed in [#4403].
///
/// Instead of trying to be clever about when gc is needed, we just run
/// `git gc --auto` and let git figure it out. It checks its own thresholds
/// (gc.auto, gc.autoPackLimit) and either does the work or exits quickly.
/// If git isn't installed, no worries - we skip it.
///
/// [#4403]: https://github.com/rust-lang/cargo/issues/4403
fn maybe_gc_repo(repo: &mut git2::Repository, gctx: &GlobalContext) -> CargoResult<()> {
    // Let git decide whether gc is actually needed based on its own thresholds
    // (gc.auto, gc.autoPackLimit). This avoids duplicating git's internal logic
    // for deciding when housekeeping is needed.
    //
    // For testing purposes, __CARGO_PACKFILE_LIMIT can be set to override
    // gc.autoPackLimit, which has the same meaning. This lets tests force gc
    // to run by setting a low threshold without depending on git's defaults.
    let mut cmd = Command::new("git");
    // Run gc in the foreground, so gc doesn't outlive Cargo cache lock.
    // Otherwise it may modify the database while it is in use.
    cmd.arg("-c").arg("gc.autoDetach=false");
    if let Ok(limit) = gctx.get_env("__CARGO_PACKFILE_LIMIT") {
        cmd.arg("-c").arg(format!("gc.autoPackLimit={limit}"));
    }
    cmd.arg("gc")
        .arg("--auto")
        // Explicitly set `GIT_DIR` so `safe.bareRepository=explicit` doesn't reject it.
        .env("GIT_DIR", repo.path())
        .current_dir(repo.path());

    match cmd.output() {
        Ok(out) => {
            debug!(
                "git-gc --auto status: {}\n\nstdout ---\n{}\nstderr ---\n{}",
                out.status,
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            if out.status.success() {
                let new = git2::Repository::open(repo.path())?;
                *repo = new;
                return Ok(());
            }
        }
        Err(e) => debug!("git-gc --auto failed to spawn: {}", e),
    }

    // Alright all else failed, let's start over.
    reinitialize(repo)
}

/// Removes temporary files left from previous activity.
///
/// If libgit2 is interrupted while indexing pack files, it will leave behind
/// some temporary files that it doesn't clean up. These can be quite large in
/// size, so this tries to clean things up.
///
/// This intentionally ignores errors. This is only an opportunistic cleaning,
/// and we don't really care if there are issues (there's unlikely anything
/// that can be done).
///
/// The git CLI has similar behavior (its temp files look like
/// `objects/pack/tmp_pack_9kUSA8`). Those files are normally deleted via `git
/// prune` which is run by `git gc`. However, it doesn't know about libgit2's
/// filenames, so they never get cleaned up.
fn clean_repo_temp_files(repo: &git2::Repository) {
    let path = repo.path().join("objects/pack/pack_git2_*");
    let Some(pattern) = path.to_str() else {
        tracing::warn!("cannot convert {path:?} to a string");
        return;
    };
    let Ok(paths) = glob::glob(pattern) else {
        return;
    };
    for path in paths {
        if let Ok(path) = path {
            match paths::remove_file(&path) {
                Ok(_) => tracing::debug!("removed stale temp git file {path:?}"),
                Err(e) => {
                    tracing::warn!("failed to remove {path:?} while cleaning temp files: {e}")
                }
            }
        }
    }
}

/// Reinitializes a given Git repository. This is useful when a Git repository
/// seems corrupted and we want to start over.
pub(crate) fn reinitialize(repo: &mut git2::Repository) -> CargoResult<()> {
    let format = repo.object_format();
    // Here we want to drop the current repository object pointed to by `repo`,
    // so we initialize temporary repository in a sub-folder, blow away the
    // existing git folder, and then recreate the git repo. Finally we blow away
    // the `tmp` folder we allocated.
    let path = repo.path().to_path_buf();
    debug!("reinitializing git repo at {:?}", path);
    let tmp = path.join("tmp");
    let bare = !repo.path().ends_with(".git");
    *repo = init(&tmp, false, format)?;
    for entry in path.read_dir()? {
        let entry = entry?;
        if entry.file_name().to_str() == Some("tmp") {
            continue;
        }
        let path = entry.path();
        drop(paths::remove_file(&path).or_else(|_| paths::remove_dir_all(&path)));
    }
    *repo = init(&path, bare, format)?;
    paths::remove_dir_all(&tmp)?;
    Ok(())
}

/// Initializes a Git repository at `path`.
fn init(path: &Path, bare: bool, format: git2::ObjectFormat) -> CargoResult<git2::Repository> {
    let mut opts = git2::RepositoryInitOptions::new();
    // Skip anything related to templates, they just call all sorts of issues as
    // we really don't want to use them yet they insist on being used. See #6240
    // for an example issue that comes up.
    opts.external_template(false);
    opts.bare(bare);
    opts.object_format(format);
    Ok(git2::Repository::init_opts(&path, &opts)?)
}

/// The result of GitHub fast path check. See [`github_fast_path`] for more.
enum FastPathRev {
    /// The local rev (determined by `reference.resolve(repo)`) is already up to
    /// date with what this rev resolves to on GitHub's server.
    UpToDate,
    /// The following SHA must be fetched in order for the local rev to become
    /// up to date.
    NeedsFetch(gix::ObjectId),
    /// Don't know whether local rev is up to date. We'll fetch _all_ branches
    /// and tags from the server and see what happens.
    Indeterminate,
}

/// Attempts GitHub's special fast path for testing if we've already got an
/// up-to-date copy of the repository.
///
/// Updating the index is done pretty regularly so we want it to be as fast as
/// possible. For registries hosted on GitHub (like the crates.io index) there's
/// a fast path available to use[^1] to tell us that there's no updates to be
/// made.
///
/// Note that this function should never cause an actual failure because it's
/// just a fast path. As a result, a caller should ignore `Err` returned from
/// this function and move forward on the normal path.
///
/// [^1]: <https://developer.github.com/v3/repos/commits/#get-the-sha-1-of-a-commit-reference>
#[tracing::instrument(skip(repo, gctx))]
fn github_fast_path(
    repo: &git2::Repository,
    url: &str,
    reference: &GitReference,
    gctx: &GlobalContext,
) -> CargoResult<FastPathRev> {
    let url = Url::parse(url)?;
    if !is_github(&url) {
        return Ok(FastPathRev::Indeterminate);
    }

    let local_object = resolve_ref(reference, repo, gctx).ok();

    let github_branch_name = match reference {
        GitReference::Branch(branch) => branch,
        GitReference::Tag(tag) => tag,
        GitReference::DefaultBranch => "HEAD",
        GitReference::Rev(rev) => {
            if rev.starts_with("refs/") {
                rev
            } else if looks_like_commit_hash(rev) {
                // `revparse_single` (used by `resolve`) is the only way to turn
                // short hash -> long hash, but it also parses other things,
                // like branch and tag names, which might coincidentally be
                // valid hex.
                //
                // We only return early if `rev` is a prefix of the object found
                // by `revparse_single`. Don't bother talking to GitHub in that
                // case, since commit hashes are permanent. If a commit with the
                // requested hash is already present in the local clone, its
                // contents must be the same as what is on the server for that
                // hash.
                //
                // If `rev` is not found locally by `revparse_single`, we'll
                // need GitHub to resolve it and get a hash. If `rev` is found
                // but is not a short hash of the found object, it's probably a
                // branch and we also need to get a hash from GitHub, in case
                // the branch has moved.
                if let Some(local_object) = local_object {
                    if is_short_hash_of(rev, local_object) {
                        debug!("github fast path already has {local_object}");
                        return Ok(FastPathRev::UpToDate);
                    }
                }
                // If `rev` is a full commit hash, the only thing it can resolve
                // to is itself. Don't bother talking to GitHub in that case
                // either. (This ensures that we always attempt to fetch the
                // commit directly even if we can't reach the GitHub API.)
                if let Some(oid) = rev_to_oid(rev) {
                    debug!("github fast path is already a full commit hash {rev}");
                    return Ok(FastPathRev::NeedsFetch(oid));
                }
                rev
            } else {
                debug!("can't use github fast path with `rev = \"{}\"`", rev);
                return Ok(FastPathRev::Indeterminate);
            }
        }
    };

    // This expects GitHub urls in the form `github.com/user/repo` and nothing
    // else
    let mut pieces = url
        .path_segments()
        .ok_or_else(|| anyhow!("no path segments on url"))?;
    let username = pieces
        .next()
        .ok_or_else(|| anyhow!("couldn't find username"))?;
    let repository = pieces
        .next()
        .ok_or_else(|| anyhow!("couldn't find repository name"))?;
    if pieces.next().is_some() {
        anyhow::bail!("too many segments on URL");
    }

    // Trim off the `.git` from the repository, if present, since that's
    // optional for GitHub and won't work when we try to use the API as well.
    let repository = repository.trim_suffix(".git");

    let url = format!(
        "https://api.github.com/repos/{}/{}/commits/{}",
        username, repository, github_branch_name,
    );
    debug!("attempting GitHub fast path for {}", url);
    let mut request =
        Request::get(url).header(http::header::ACCEPT, "application/vnd.github.3.sha");
    if let Some(local_object) = local_object {
        request = request.header(http::header::IF_NONE_MATCH, &format!("\"{local_object}\""));
    }
    let response = gctx
        .http_async()?
        .request_blocking(request.body(Vec::new())?)?;
    let response_code = response.status();
    if response_code == StatusCode::NOT_MODIFIED {
        debug!("github fast path up-to-date");
        Ok(FastPathRev::UpToDate)
    } else if response_code == StatusCode::OK
        && let Some(oid_to_fetch) = rev_to_oid(str::from_utf8(&response.body())?)
    {
        // response expected to be a full hash hexstring (40 or 64 chars)
        debug!("github fast path fetch {oid_to_fetch}");
        Ok(FastPathRev::NeedsFetch(oid_to_fetch))
    } else {
        // Usually response_code == 404 if the repository does not exist, and
        // response_code == 422 if exists but GitHub is unable to resolve the
        // requested rev.
        debug!("github fast path bad response code {response_code}");
        Ok(FastPathRev::Indeterminate)
    }
}

/// Whether a `url` is one from GitHub.
fn is_github(url: &Url) -> bool {
    url.host_str() == Some("github.com")
}

// Give some messages on GitHub PR URL given as is
pub(crate) fn note_github_pull_request(url: &str) -> Option<String> {
    if let Ok(url) = url.parse::<Url>()
        && is_github(&url)
    {
        let path_segments = url
            .path_segments()
            .map(|p| p.into_iter().collect::<Vec<_>>())
            .unwrap_or_default();
        if let [owner, repo, "pull", pr_number, ..] = path_segments[..] {
            let repo_url = format!("https://github.com/{owner}/{repo}.git");
            let rev = format!("refs/pull/{pr_number}/head");
            return Some(format!(
                concat!(
                    "\n\nnote: GitHub url {} is not a repository\n",
                    "help: to specify a pull request as a dependency, replace the dependency with:\n",
                    "       `git = \"{}\" rev = \"{}\"`",
                ),
                url, repo_url, rev
            ));
        }
    }

    None
}

pub(crate) fn note_ssh_config(gctx: &GlobalContext) -> CargoResult<Option<&'static str>> {
    let net_config = gctx.net_config()?;
    if let Some(ssh_config) = net_config.ssh.as_ref()
        && ssh_config.known_hosts.is_some()
    {
        Ok(Some(
            "
note: `cargo`s `net.ssh.known-hosts` is not applied to `git`, check your system SSH configuration to ensure it is set there",
        ))
    } else {
        Ok(None)
    }
}

pub(crate) fn note_git_config(gctx: &GlobalContext) -> CargoResult<Option<String>> {
    let mut fields = Vec::new();

    // As this is for errors, the focus is on things that impact functionality
    let http_config = gctx.http_config()?;
    if http_config.proxy.is_some() {
        fields.push("http.proxy (git: http.proxy)");
    }
    if http_config.low_speed_limit.is_some() {
        fields.push("http.low-speed-limit (git: http.lowSpeedLimit)");
    }
    if http_config.timeout.is_some() {
        fields.push("http.timeout (git: http.lowSpeedTime)");
    }
    if http_config.cainfo.is_some() {
        fields.push("http.cainfo (git: http.sslCAInfo)");
    }
    if http_config.proxy_cainfo.is_some() {
        fields.push("http.proxy-cainfo (git: http.proxySSLCAInfo)");
    }
    if http_config.check_revoke.is_some() {
        fields.push("http.check-revoke (git: http.schannelCheckRevoke)");
    }
    if http_config.multiplexing.is_some() {
        fields.push("http.multiplexing (git: http.version)");
    }
    if http_config.ssl_version.is_some() {
        fields.push("http.ssl-version (git: http.sslVersion)");
    }

    if !fields.is_empty() {
        Ok(Some(format!("
note: `cargo` does not apply the following config to `git`, check your git configuration to ensure they are set there
    {}", fields.join("\n    "))))
    } else {
        Ok(None)
    }
}

/// Whether a `rev` looks like a commit hash (ASCII hex digits).
fn looks_like_commit_hash(rev: &str) -> bool {
    rev.len() >= 7 && rev.chars().all(|ch| ch.is_ascii_hexdigit())
}

/// Whether `rev` is a shorter hash of `oid`.
fn is_short_hash_of(rev: &str, oid: gix::ObjectId) -> bool {
    let long_hash = oid.to_string();
    match long_hash.get(..rev.len()) {
        Some(truncated_long_hash) => truncated_long_hash.eq_ignore_ascii_case(rev),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scp_to_ssh_produces_parseable_cache_urls() {
        assert!(
            "git@github.com:foo/bar.git".into_url().is_err(),
            "SourceId needs a WHATWG URL, which cannot represent SCP syntax"
        );
        for (input, expected) in [
            (
                "git@github.com:foo/bar.git",
                "ssh://git@github.com/foo/bar.git",
            ),
            (
                "git@github.com:/foo/bar.git",
                "ssh://git@github.com/foo/bar.git",
            ),
            ("git@github.com:~/bar.git", "ssh://git@github.com/~/bar.git"),
            (
                "git@github.com:~other/bar.git",
                "ssh://git@github.com/~other/bar.git",
            ),
            ("host:foo/bar.git", "ssh://host/foo/bar.git"),
        ] {
            let url = scp_to_ssh(input).unwrap();
            assert_eq!(
                url, expected,
                "conversion must preserve the pre-update cache URL"
            );
            let cache_url = url.as_str().into_url().unwrap();
            let source_id = SourceId::for_git(&cache_url, GitReference::DefaultBranch).unwrap();
            assert_eq!(source_id.url().as_str(), expected);
        }
        assert!(scp_to_ssh("https://github.com/foo/bar.git").is_none());
    }

    #[test]
    fn github_fast_path_full_hash_returns_needs_fetch() {
        let temp_dir = tempfile::TempDir::new().unwrap();
        let repo = git2::Repository::init_bare(temp_dir.path()).unwrap();
        let full_hash = "c9040898c9183ddbb9402dcbf749ed06d6ea90ad";
        let reference = GitReference::Rev(full_hash.to_string());
        let gctx = GlobalContext::default().unwrap();
        let expected_oid = rev_to_oid(full_hash).unwrap();

        let result =
            github_fast_path(&repo, "https://github.com/user/repo", &reference, &gctx).unwrap();

        assert!(matches!(result, FastPathRev::NeedsFetch(oid) if oid == expected_oid));
    }

    #[test]
    fn test_absolute_submodule_url() {
        let cases = [
            (
                "ssh://git@gitub.com/rust-lang/cargo",
                "git@github.com:rust-lang/cargo.git",
                "git@github.com:rust-lang/cargo.git",
            ),
            (
                "ssh://git@gitub.com/rust-lang/cargo",
                "./",
                "ssh://git@gitub.com/rust-lang/cargo/",
            ),
            (
                "ssh://git@gitub.com/rust-lang/cargo",
                "../",
                "ssh://git@gitub.com/rust-lang/",
            ),
            (
                "ssh://git@gitub.com/rust-lang/cargo",
                "./foo",
                "ssh://git@gitub.com/rust-lang/cargo/foo",
            ),
            (
                "ssh://git@gitub.com/rust-lang/cargo/",
                "./foo",
                "ssh://git@gitub.com/rust-lang/cargo/foo",
            ),
            (
                "ssh://git@gitub.com/rust-lang/cargo/",
                "../foo",
                "ssh://git@gitub.com/rust-lang/foo",
            ),
            (
                "ssh://git@gitub.com/rust-lang/cargo",
                "../foo",
                "ssh://git@gitub.com/rust-lang/foo",
            ),
            (
                "ssh://git@gitub.com/rust-lang/cargo",
                "../foo/bar/../baz",
                "ssh://git@gitub.com/rust-lang/foo/baz",
            ),
            (
                "git@github.com:rust-lang/cargo.git",
                "ssh://git@gitub.com/rust-lang/cargo",
                "ssh://git@gitub.com/rust-lang/cargo",
            ),
            (
                "git@github.com:rust-lang/cargo.git",
                "./",
                "git@github.com:rust-lang/cargo.git/./",
            ),
            (
                "git@github.com:rust-lang/cargo.git",
                "../",
                "git@github.com:rust-lang/cargo.git/../",
            ),
            (
                "git@github.com:rust-lang/cargo.git",
                "./foo",
                "git@github.com:rust-lang/cargo.git/./foo",
            ),
            (
                "git@github.com:rust-lang/cargo.git/",
                "./foo",
                "git@github.com:rust-lang/cargo.git/./foo",
            ),
            (
                "git@github.com:rust-lang/cargo.git",
                "../foo",
                "git@github.com:rust-lang/cargo.git/../foo",
            ),
            (
                "git@github.com:rust-lang/cargo.git/",
                "../foo",
                "git@github.com:rust-lang/cargo.git/../foo",
            ),
            (
                "git@github.com:rust-lang/cargo.git",
                "../foo/bar/../baz",
                "git@github.com:rust-lang/cargo.git/../foo/bar/../baz",
            ),
        ];

        for (base_url, submodule_url, expected) in cases {
            let url = absolute_submodule_url(base_url, submodule_url).unwrap();
            assert_eq!(
                expected, url,
                "base `{base_url}`; submodule `{submodule_url}`"
            );
        }
    }

    #[test]
    fn test_scp_to_ssh() {
        // Standard SCP-like URLs should be converted to ssh:// form.
        assert_eq!(
            scp_to_ssh("git@github.com:rust-lang/cargo.git"),
            Some("ssh://git@github.com/rust-lang/cargo.git".to_string()),
        );
        assert_eq!(
            scp_to_ssh("git@github.com:foo/bar.git"),
            Some("ssh://git@github.com/foo/bar.git".to_string()),
        );
        // A path starting with '~' should also be converted.
        assert_eq!(
            scp_to_ssh("git@github.com:~user/repo.git"),
            Some("ssh://git@github.com/~user/repo.git".to_string()),
        );
        // Non-SCP URLs should not be converted and return None.
        assert_eq!(scp_to_ssh("ssh://git@github.com/rust-lang/cargo.git"), None);
        assert_eq!(scp_to_ssh("https://github.com/rust-lang/cargo.git"), None);
        // Unparsable input should also return None.
        assert_eq!(scp_to_ssh("not-a-url"), None);
    }

    const FULL_SHA1: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn rev_to_oid_accepts_full_sha1() {
        assert_eq!(rev_to_oid(FULL_SHA1).unwrap().to_string(), FULL_SHA1);
    }

    #[test]
    fn rev_to_oid_accepts_uppercase_sha1() {
        let upper = FULL_SHA1.to_ascii_uppercase();
        assert_eq!(rev_to_oid(&upper).unwrap().to_string(), FULL_SHA1);
    }

    #[test]
    fn rev_to_oid_rejects_short_hash() {
        // libgit2 used to zero-pad these (#13188)
        assert!(rev_to_oid("0123456").is_none());
    }

    #[test]
    fn rev_to_oid_rejects_wrong_length() {
        assert!(rev_to_oid(&FULL_SHA1[..39]).is_none());
        assert!(rev_to_oid(&format!("{FULL_SHA1}8")).is_none());
    }

    #[test]
    fn rev_to_oid_rejects_non_hex() {
        let bad = format!("{}g", &FULL_SHA1[..39]);
        assert!(rev_to_oid(&bad).is_none());
    }

    #[test]
    fn rev_to_oid_sha256_length() {
        let sha256 = "0123456789abcdef".repeat(4);
        assert_eq!(rev_to_oid(&sha256).unwrap().to_string(), sha256);
    }

    #[test]
    fn is_short_hash_of_matches_prefix() {
        let oid = rev_to_oid(FULL_SHA1).unwrap();
        assert!(is_short_hash_of("0123456", oid));
        assert!(is_short_hash_of("0123456789ABCDEF", oid));
        assert!(is_short_hash_of(FULL_SHA1, oid));
    }

    #[test]
    fn is_short_hash_of_rejects_mismatch() {
        let oid = rev_to_oid(FULL_SHA1).unwrap();
        assert!(!is_short_hash_of("1234567", oid));
        assert!(!is_short_hash_of(&format!("{FULL_SHA1}0"), oid));
    }

    struct ResolveFixture {
        _dir: tempfile::TempDir,
        repo: git2::Repository,
        first: gix::ObjectId,
        second: gix::ObjectId,
        annotated_tag: git2::Oid,
    }

    fn resolve_fixture() -> ResolveFixture {
        let dir = tempfile::tempdir().unwrap();
        let repo = git2::Repository::init_bare(dir.path()).unwrap();
        let (first, second, annotated_tag) = {
            let sig = git2::Signature::new("t", "t@example.com", &git2::Time::new(0, 0)).unwrap();
            let tree_id = repo.treebuilder(None).unwrap().write().unwrap();
            let tree = repo.find_tree(tree_id).unwrap();
            let first = repo.commit(None, &sig, &sig, "first", &tree, &[]).unwrap();
            let parent = repo.find_commit(first).unwrap();
            let second = repo
                .commit(None, &sig, &sig, "second", &tree, &[&parent])
                .unwrap();
            repo.reference("refs/remotes/origin/main", second, false, "")
                .unwrap();
            repo.reference_symbolic(
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/main",
                false,
                "",
            )
            .unwrap();
            repo.reference("refs/remotes/origin/tags/light", first, false, "")
                .unwrap();
            let tag = repo
                .tag_annotation_create("annotated", parent.as_object(), &sig, "msg")
                .unwrap();
            repo.reference("refs/remotes/origin/tags/annotated", tag, false, "")
                .unwrap();
            (first, second, tag)
        };
        ResolveFixture {
            _dir: dir,
            repo,
            first: gix::ObjectId::try_from(first.as_bytes()).unwrap(),
            second: gix::ObjectId::try_from(second.as_bytes()).unwrap(),
            annotated_tag,
        }
    }

    /// Resolves `r` with libgit2 and, if `git` is installed, with the git
    /// CLI too, and checks that both agree.
    fn resolve(f: &ResolveFixture, r: GitReference) -> Option<gix::ObjectId> {
        let libgit2 = resolve_ref_with_libgit2(&r, &f.repo).ok();
        if git_version().is_some() {
            let cli = resolve_ref_with_cli(&r, f.repo.path()).ok();
            assert_eq!(cli, libgit2, "git CLI and libgit2 disagree on {r:?}");
        }
        libgit2
    }
    #[test]
    fn resolve_ref_cases() {
        let f = resolve_fixture();
        let full = f.first.to_string();
        let cases = [
            // Branches and default branch
            (GitReference::Branch("main".into()), Some(f.second)),
            (GitReference::DefaultBranch, Some(f.second)),
            // Tags peel to the tagged commit
            (GitReference::Tag("light".into()), Some(f.first)),
            (GitReference::Tag("annotated".into()), Some(f.first)),
            // Revs - hash, ref names, tag objects
            (GitReference::Rev(full.clone()), Some(f.first)),
            (GitReference::Rev(full[..7].into()), Some(f.first)),
            (
                GitReference::Rev("refs/remotes/origin/main".into()),
                Some(f.second),
            ),
            (
                GitReference::Rev(f.annotated_tag.to_string()),
                Some(f.first),
            ),
            // libgit2 already accepts revision syntax in `rev`.
            (
                GitReference::Rev("refs/remotes/origin/main~1".into()),
                Some(f.first),
            ),
            // Missing refs
            (GitReference::Branch("nope".into()), None),
            (GitReference::Tag("nope".into()), None),
            (GitReference::Rev("nope".into()), None),
            // ~, ^ and : aren't valid in branch or tag names
            (GitReference::Branch("main~1".into()), None),
            (GitReference::Branch("main^".into()), None),
            (GitReference::Branch("main:filename".into()), None),
            (GitReference::Tag("light~1".into()), None),
        ];
        for (r, expected) in cases {
            assert_eq!(resolve(&f, r.clone()), expected, "{r:?}");
        }
    }

    /// `contains` via libgit2, checked against the git CLI if installed.
    fn contains(f: &ResolveFixture, oid: gix::ObjectId) -> bool {
        let libgit2 = contains_with_libgit2(&f.repo, oid);
        if git_version().is_some() {
            let cli = contains_with_cli(f.repo.path(), oid);
            assert_eq!(cli, libgit2, "git CLI and libgit2 disagree on {oid}");
        }
        libgit2
    }

    /// `short_id` via libgit2, checked against the git CLI if installed.
    fn short_id(f: &ResolveFixture, oid: gix::ObjectId) -> String {
        let libgit2 = short_id_with_libgit2(&f.repo, oid).unwrap();
        if git_version().is_some() {
            let cli = short_id_with_cli(f.repo.path(), oid).unwrap();
            assert_eq!(cli, libgit2, "git CLI and libgit2 disagree on {oid}");
        }
        libgit2
    }

    #[test]
    fn contains_cases() {
        let f = resolve_fixture();
        let tag = gix::ObjectId::try_from(f.annotated_tag.as_bytes()).unwrap();
        let missing = rev_to_oid(FULL_SHA1).unwrap();
        let cases = [
            (f.first, true),
            (f.second, true),
            (tag, true),
            (missing, false),
        ];
        for (oid, expected) in cases {
            assert_eq!(contains(&f, oid), expected, "{oid}");
        }
    }

    #[test]
    fn short_id_cases() {
        let f = resolve_fixture();
        for oid in [f.first, f.second] {
            assert_eq!(short_id(&f, oid), oid.to_string()[..7], "{oid}");
        }
    }

    #[test]
    fn short_id_ambiguous_prefix() {
        let f = resolve_fixture();
        // Both blob ids start with `6a9bdd0`.
        let a = f.repo.blob(b"cargo-5063").unwrap();
        let b = f.repo.blob(b"cargo-8732").unwrap();
        for id in [a, b] {
            let oid = gix::ObjectId::try_from(id.as_bytes()).unwrap();
            assert_eq!(short_id(&f, oid), oid.to_string()[..8], "{oid}");
        }
    }
}

/// Parses a full hex object ID
///
/// Unlike `libgit2`, `gix` rejects inputs that aren't exactly the length of a
/// full hash rather than zero-padding it.
///
/// See:
///
/// * <https://github.com/rust-lang/cargo/issues/13188>
/// * <https://github.com/rust-lang/cargo/issues/13968>
pub(super) fn rev_to_oid(rev: &str) -> Option<gix::ObjectId> {
    gix::ObjectId::from_hex(rev.as_bytes()).ok()
}

/// Converts a `gix` object ID to a `git2` one, for code still on libgit2.
///
/// Temporary while migrating off libgit2; see #17824.
pub(crate) fn gix_to_git2_oid(id: gix::ObjectId) -> CargoResult<git2::Oid> {
    Ok(git2::Oid::from_bytes(id.as_slice())?)
}
