use std::{
    env,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};

pub(crate) fn home() -> Result<PathBuf> {
    env::var_os("HOME").map(PathBuf::from).context("HOME is not set")
}

pub(crate) fn config_home() -> Result<PathBuf> {
    xdg_home("XDG_CONFIG_HOME", ".config")
}

pub(crate) fn config_dir() -> Result<PathBuf> {
    Ok(config_home()?.join("cozydot"))
}

pub(crate) fn state_home() -> Result<PathBuf> {
    xdg_home("XDG_STATE_HOME", ".local/state")
}

pub(crate) fn data_home() -> Result<PathBuf> {
    xdg_home("XDG_DATA_HOME", ".local/share")
}

/// `~/.config/cozydot/config.yaml`
pub(crate) fn config_path() -> Result<PathBuf> {
    Ok(config_dir()?.join("config.yaml"))
}

/// `path` with `~` in place of $HOME
pub(crate) fn tilde(path: &Path) -> Result<PathBuf> {
    Ok(path.strip_prefix(home()?).map_or_else(|_| path.to_path_buf(), |relative| Path::new("~").join(relative)))
}

fn xdg_home(variable: &str, default: &str) -> Result<PathBuf> {
    // empty XDG values fall back to HOME while non-empty values must be absolute
    if let Some(path) = env::var_os(variable).filter(|path| !path.is_empty()) {
        let path = PathBuf::from(path);
        ensure!(path.is_absolute(), "{variable} must be an absolute path");
        return Ok(path);
    }
    Ok(home()?.join(default))
}
