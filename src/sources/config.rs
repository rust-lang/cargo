//! Implementation of configuration for various sources.
//!
//! This module will parse the various `source.*` TOML configuration keys into a
//! structure usable by Cargo itself. Currently, this is primarily used to map
//! sources to one another via the `replace-with` key in `.cargo/config`.

use anyhow::{Context as _, bail};
use cargo_util::collections::HashMap;
use tracing::debug;
use url::Url;

use crate::context::{self, OptValue, SourceConfigDef};
use crate::sources::local_overlay::DependencyConfusionThreatOverlaySource;
use crate::sources::source::Source;
use crate::sources::{CRATES_IO_REGISTRY, ReplacedSource};
use crate::util::errors::CargoResult;
use crate::util::{GlobalContext, IntoUrl};
use crate::workspace::GitReference;
use crate::workspace::SourceId;

/// Represents the entire [`[source]` replacement table][1] in Cargo configuration.
///
/// [1]: https://doc.rust-lang.org/nightly/cargo/reference/config.html#source
#[derive(Clone)]
pub struct SourceConfigMap<'gctx> {
    /// Mapping of source name to the toml configuration.
    cfgs: HashMap<String, SourceConfig>,
    /// Mapping of [`SourceId`] to the source name.
    id2name: HashMap<SourceId, String>,
    /// Mapping of sources to local registries that will be overlaid on them.
    local_overlays: HashMap<SourceId, SourceId>,
    /// The source name with `overlay-with` set, and the overlay registry it names.
    overlay: Option<(String, SourceId)>,
    gctx: &'gctx GlobalContext,
}

/// Configuration for a particular source, found in TOML looking like:
///
/// ```toml
/// [source.crates-io]
/// registry = 'https://github.com/rust-lang/crates.io-index'
/// replace-with = 'foo'    # optional
/// ```
#[derive(Clone)]
struct SourceConfig {
    /// `SourceId` this source corresponds to, inferred from the various
    /// defined keys in the configuration.
    id: SourceId,

    /// Whether or not this source is replaced with another.
    ///
    /// This field is a tuple of `(name, location)` where `location` is where
    /// this configuration key was defined (such as the `.cargo/config` path
    /// or the environment variable name).
    replace_with: Option<(String, String)>,
}

impl<'gctx> SourceConfigMap<'gctx> {
    /// Like [`SourceConfigMap::empty`] but includes sources from source
    /// replacement configurations.
    pub fn new(gctx: &'gctx GlobalContext) -> CargoResult<SourceConfigMap<'gctx>> {
        let mut base = SourceConfigMap::empty(gctx)?;
        let sources: Option<HashMap<String, SourceConfigDef>> = gctx.get(["source"])?;
        if let Some(sources) = sources {
            let mut overlays = Vec::new();
            for (key, mut value) in sources {
                base.collect_overlay(&key, value.overlay_with.take(), &mut overlays)?;
                base.add_config(key, value)?;
            }
            base.configure_overlay(overlays)?;
        }

        Ok(base)
    }

    fn collect_overlay(
        &self,
        key: &str,
        overlay: Option<String>,
        overlays: &mut Vec<(String, String)>,
    ) -> CargoResult<()> {
        let Some(overlay) = overlay else {
            return Ok(());
        };
        if self.gctx.cli_unstable().registry_overlay {
            overlays.push((key.to_owned(), overlay));
        } else {
            self.gctx.shell().warn(format!(
                "ignoring `source.{key}.overlay-with` without `-Zregistry-overlay`"
            ))?;
        }
        Ok(())
    }

    fn configure_overlay(&mut self, mut overlays: Vec<(String, String)>) -> CargoResult<()> {
        if overlays.len() > 1 {
            overlays.sort();
            let keys = overlays
                .iter()
                .map(|(primary, _)| format!("`source.{primary}.overlay-with`"))
                .collect::<Vec<_>>();
            bail!(
                "only one source can set `overlay-with`, found {}",
                keys.join(", ")
            )
        }
        if let Some((primary, overlay)) = overlays.pop() {
            let overlay_id = self.validate_overlay(&primary, &overlay)?;
            self.overlay = Some((primary, overlay_id));
        }
        Ok(())
    }

    /// Check that `primary` can be overlaid with `overlay`, and return the overlay registry.
    fn validate_overlay(&self, primary: &str, overlay: &str) -> CargoResult<SourceId> {
        // Like `replace-with`, `overlay-with` can name a `[source]` table or a `[registries]` entry.
        let (overlay_key, overlay_id) = if let Some(cfg) = self.cfgs.get(overlay) {
            (format!("source.{overlay}"), cfg.id)
        } else if let Ok(id) = SourceId::alt_registry(self.gctx, overlay) {
            (format!("registries.{overlay}"), id)
        } else {
            bail!(
                "`source.{primary}.overlay-with` refers to unknown source or registry `{overlay}`"
            );
        };
        let primary_id = self.cfgs[primary].id;
        // crates.io has separate Git and sparse source IDs.
        let same_registry =
            |a: SourceId, b: SourceId| a == b || (a.is_crates_io() && b.is_crates_io());
        if !primary_id.is_remote_registry() {
            bail!("`source.{primary}.overlay-with` is only supported on registries");
        }
        if !overlay_id.is_remote_registry() || same_registry(primary_id, overlay_id) {
            bail!("`source.{primary}.overlay-with` must refer to a separate registry");
        }
        let (_, primary_end) = self.resolve_replacement(primary)?;
        let (_, overlay_end) = self.resolve_replacement(overlay)?;
        if same_registry(primary_end, overlay_end) {
            bail!(
                "`source.{primary}` and its overlay `{overlay_key}` are replaced by the same source"
            );
        }
        Ok(overlay_id)
    }

    /// Whether any source sets `overlay-with`.
    pub(crate) fn has_overlay(&self) -> bool {
        self.overlay.is_some()
    }

    /// Ignore the configured `overlay-with`.
    pub(crate) fn disable_overlay_registry(&mut self) {
        self.overlay = None;
    }

    /// Return the overlay registry that serves overlay versions for the `primary` source, if any.
    pub(crate) fn overlay_for(&self, primary: SourceId) -> Option<SourceId> {
        let (name, overlay) = self.overlay.as_ref()?;
        (self.id2name.get(&primary)? == name).then_some(*overlay)
    }

    /// Like [`SourceConfigMap::new`] but includes sources from source
    /// replacement configurations.
    pub fn new_with_local_overlays(
        gctx: &'gctx GlobalContext,
        overlays: impl IntoIterator<Item = (SourceId, SourceId)>,
    ) -> CargoResult<SourceConfigMap<'gctx>> {
        let mut base = SourceConfigMap::new(gctx)?;
        base.local_overlays = overlays.into_iter().collect();
        Ok(base)
    }

    /// Creates the default set of sources that doesn't take `[source]`
    /// replacement into account.
    pub fn empty(gctx: &'gctx GlobalContext) -> CargoResult<SourceConfigMap<'gctx>> {
        let mut base = SourceConfigMap {
            cfgs: HashMap::default(),
            id2name: HashMap::default(),
            local_overlays: HashMap::default(),
            overlay: None,
            gctx,
        };
        base.add(
            CRATES_IO_REGISTRY,
            SourceConfig {
                id: SourceId::crates_io(gctx)?,
                replace_with: None,
            },
        )?;
        if SourceId::crates_io_is_sparse(gctx)? {
            base.add(
                CRATES_IO_REGISTRY,
                SourceConfig {
                    id: SourceId::crates_io_maybe_sparse_http(gctx)?,
                    replace_with: None,
                },
            )?;
        }
        if let Ok(url) = gctx.get_env("__CARGO_TEST_CRATES_IO_URL_DO_NOT_USE_THIS") {
            base.add(
                CRATES_IO_REGISTRY,
                SourceConfig {
                    id: SourceId::for_alt_registry(&url.parse()?, CRATES_IO_REGISTRY)?,
                    replace_with: None,
                },
            )?;
        }
        Ok(base)
    }

    /// Returns the [`GlobalContext`] this source config map is associated with.
    pub fn gctx(&self) -> &'gctx GlobalContext {
        self.gctx
    }

    /// Follow `replace-with` from `orig_name` to the final source name and ID without loading
    /// the source.
    fn resolve_replacement<'a>(&'a self, orig_name: &'a str) -> CargoResult<(&'a str, SourceId)> {
        let mut name = orig_name;
        let mut cfg_loc = "";
        loop {
            let Some(cfg) = self.cfgs.get(name) else {
                // Attempt to interpret the source name as an alt registry name
                if let Ok(alt_id) = SourceId::alt_registry(self.gctx, name) {
                    debug!("following pointer to registry {}", name);
                    return Ok((name, alt_id));
                }
                bail!(
                    "could not find a configured source with the \
                     name `{}` when attempting to lookup `{}` \
                     (configuration in `{}`)",
                    name,
                    orig_name,
                    cfg_loc
                );
            };
            match &cfg.replace_with {
                Some((s, c)) => {
                    name = s;
                    cfg_loc = c;
                }
                None => return Ok((name, cfg.id)),
            }
            debug!("following pointer to {}", name);
            if name == orig_name {
                bail!(
                    "detected a cycle of `replace-with` sources, the source \
                     `{}` is eventually replaced with itself \
                     (configuration in `{}`)",
                    name,
                    cfg_loc
                )
            }
        }
    }

    /// Gets the [`Source`] for a given [`SourceId`].
    pub fn load(&self, id: SourceId) -> CargoResult<Box<dyn Source + 'gctx>> {
        debug!("loading: {}", id);

        let Some(orig_name) = self.id2name.get(&id) else {
            return self.load_with_local_overlay(id);
        };
        let (name, new_id) = self.resolve_replacement(orig_name)?;
        // Nothing to replace if the chain ends at `id`'s own `[source]` table. A `[registries]`
        // name is still wrapped in `ReplacedSource`, even if it resolves to `id`.
        if new_id == id && self.cfgs.contains_key(name) {
            return self.load_with_local_overlay(id);
        }
        let new_id = new_id.with_precise_from(id);
        let new_src = self.load_with_local_overlay(new_id)?;
        let old_src = id.load(self.gctx)?;
        if !new_src.supports_checksums() && old_src.supports_checksums() {
            bail!(
                "\
cannot replace `{orig}` with `{name}`, the source `{orig}` supports \
checksums, but `{name}` does not

a lock file compatible with `{orig}` cannot be generated in this situation
",
                orig = orig_name,
                name = name
            );
        }

        if old_src.requires_precise() && !id.has_precise() {
            bail!(
                "\
the source {orig} requires a lock file to be present first before it can be
used against vendored source code

remove the source replacement configuration, generate a lock file, and then
restore the source replacement configuration to continue the build
",
                orig = orig_name
            );
        }

        Ok(Box::new(ReplacedSource::new(id, new_id, new_src)))
    }

    /// Gets the [`Source`] for a given [`SourceId`] without performing any source replacement.
    fn load_with_local_overlay(&self, id: SourceId) -> CargoResult<Box<dyn Source + 'gctx>> {
        let src = id.load(self.gctx)?;
        if let Some(overlay_id) = self.local_overlays.get(&id) {
            let overlay = overlay_id.load(self.gctx())?;
            Ok(Box::new(DependencyConfusionThreatOverlaySource::new(
                overlay, src,
            )))
        } else {
            Ok(src)
        }
    }

    /// Adds a source config with an associated name.
    fn add(&mut self, name: &str, cfg: SourceConfig) -> CargoResult<()> {
        if let Some(old_name) = self.id2name.insert(cfg.id, name.to_string()) {
            // The user is allowed to redefine the built-in crates-io
            // definition from `empty()`.
            if name != CRATES_IO_REGISTRY {
                bail!(
                    "source `{}` defines source {}, but that source is already defined by `{}`\n\
                     note: Sources are not allowed to be defined multiple times.",
                    name,
                    cfg.id,
                    old_name
                );
            }
        }
        self.cfgs.insert(name.to_string(), cfg);
        Ok(())
    }

    /// Adds a source config from TOML definition.
    fn add_config(&mut self, name: String, def: SourceConfigDef) -> CargoResult<()> {
        let mut srcs = Vec::new();
        if let Some(registry) = def.registry {
            let url = url(&registry, &format!("source.{}.registry", name))?;
            srcs.push(SourceId::for_source_replacement_registry(&url, &name)?);
        }
        if let Some(local_registry) = def.local_registry {
            let path = local_registry.resolve(self.gctx.cwd());
            srcs.push(SourceId::for_local_registry(&path)?);
        }
        if let Some(directory) = def.directory {
            let path = directory.resolve(self.gctx.cwd());
            srcs.push(SourceId::for_directory(&path)?);
        }
        if let Some(git) = def.git {
            let url = url(&git, &format!("source.{}.git", name))?;
            let reference = match def.branch {
                Some(b) => GitReference::Branch(b.val),
                None => match def.tag {
                    Some(b) => GitReference::Tag(b.val),
                    None => match def.rev {
                        Some(b) => GitReference::Rev(b.val),
                        None => GitReference::DefaultBranch,
                    },
                },
            };
            srcs.push(SourceId::for_git(&url, reference)?);
        } else {
            let check_not_set = |key, v: OptValue<String>| {
                if let Some(val) = v {
                    bail!(
                        "source definition `source.{}` specifies `{}`, \
                         but that requires a `git` key to be specified (in {})",
                        name,
                        key,
                        val.definition
                    );
                }
                Ok(())
            };
            check_not_set("branch", def.branch)?;
            check_not_set("tag", def.tag)?;
            check_not_set("rev", def.rev)?;
        }
        if name == CRATES_IO_REGISTRY && srcs.is_empty() {
            srcs.push(SourceId::crates_io_maybe_sparse_http(self.gctx)?);
        }

        match srcs.len() {
            0 => bail!(
                "no source location specified for `source.{}`, need \
                 `registry`, `local-registry`, `directory`, or `git` defined",
                name
            ),
            1 => {}
            _ => bail!(
                "more than one source location specified for `source.{}`",
                name
            ),
        }
        let src = srcs[0];

        let replace_with = def
            .replace_with
            .map(|val| (val.val, val.definition.to_string()));

        self.add(
            &name,
            SourceConfig {
                id: src,
                replace_with,
            },
        )?;

        return Ok(());

        fn url(val: &context::Value<String>, key: &str) -> CargoResult<Url> {
            let url = val.val.into_url().with_context(|| {
                format!(
                    "configuration key `{}` specified an invalid \
                     URL (in {})",
                    key, val.definition
                )
            })?;

            Ok(url)
        }
    }
}
