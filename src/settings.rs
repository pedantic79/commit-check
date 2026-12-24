//! Finds and loads the configuration files.

use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use commit_check::config::{Config, Layers};

const REPO_FILE: &str = ".commit-check.toml";

/// Load the user's settings, then those of the repository at `repo_root`.
pub fn load(repo_root: Option<&Path>) -> Result<Config> {
    let user_file = user_config_dir().map(|dir| dir.join("commit-check/config.toml"));
    let repo_file = repo_root.map(|root| root.join(REPO_FILE));

    let mut layers = Layers::default();
    for path in [user_file, repo_file].into_iter().flatten() {
        let document = match fs::read_to_string(&path) {
            Ok(document) => document,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(error).with_context(|| format!("cannot read '{}'", path.display()));
            }
        };

        layers
            .push(&document)
            .map_err(|error| anyhow!("invalid config '{}': {error}", path.display()))?;
    }
    layers
        .build()
        .map_err(|error| anyhow!("invalid config: {error}"))
}

/// `$XDG_CONFIG_HOME`, which must be absolute to count, or `~/.config`.
fn user_config_dir() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| env::home_dir().map(|home| home.join(".config")))
}
