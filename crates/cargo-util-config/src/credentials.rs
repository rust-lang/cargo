//! `$CARGO_HOME/credentials.toml`

use std::fs;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context as _;
use anyhow::Result;

use super::schema::RegistryCredential;

/// Registry credentials from `$CARGO_HOME/credentials.toml`.
#[derive(Debug)]
pub struct CredentialsFile {
    path: PathBuf,
    table: toml::Table,
}

impl CredentialsFile {
    /// Reads credentials from the file at `path`.
    pub fn read(path: PathBuf) -> Result<Self> {
        let contents = fs::read_to_string(&path)
            .with_context(|| format!("failed to read configuration file `{}`", path.display()))?;
        let mut table = contents.parse::<toml::Table>().with_context(|| {
            format!("could not parse TOML configuration in `{}`", path.display())
        })?;

        // Backwards compatibility for the old `.cargo/credentials` layout,
        // which kept the crates.io token at the top level.
        if let Some(token) = table.remove("token") {
            table
                .entry("registry")
                .or_insert_with(|| toml::Table::from_iter([("token".to_owned(), token)]).into());
        }

        Ok(Self { path, table })
    }

    /// Path of the file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Credentials for crates.io from `[registry]`.
    pub fn crates_io(&self) -> Result<Option<RegistryCredential>> {
        let Some(entry) = self.table.get("registry") else {
            return Ok(None);
        };
        let credential = entry
            .clone()
            .try_into()
            .with_context(|| format!("failed to read `registry` in `{}`", self.path.display()))?;
        Ok(Some(credential))
    }

    /// Credentials for the alt registry from `[registries.<name>]`.
    pub fn alt_registry(&self, name: &str) -> Result<Option<RegistryCredential>> {
        let Some(entry) = self.table.get("registries").and_then(|r| r.get(name)) else {
            return Ok(None);
        };
        let credential = entry.clone().try_into().with_context(|| {
            format!(
                "failed to read `registries.{name}` in `{}`",
                self.path.display()
            )
        })?;
        Ok(Some(credential))
    }
}
