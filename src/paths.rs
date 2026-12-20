//! Resolve XDG & cozydot file paths

use std::{
    env,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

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

// replace $HOME with ~ for user-facing messages
pub(crate) fn shorten_home(path: &Path) -> Result<PathBuf> {
    match path.strip_prefix(home()?) {
        Ok(relative) => Ok(Path::new("~").join(relative)),
        Err(_) => Ok(path.to_path_buf()),
    }
}

fn xdg_home(variable: &str, default: &str) -> Result<PathBuf> {
    if let Some(path) = env::var_os(variable).filter(|path| !path.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    Ok(home()?.join(default))
}
