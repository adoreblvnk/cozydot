//! Resolve XDG & cozydot paths & write files safely

use std::{
    env,
    fs::{self, File},
    io::{self, Write},
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, bail};

/// `~/.config/cozydot/config.yaml`
pub(crate) fn config_path() -> Result<PathBuf> {
    Ok(config_dir()?.join("config.yaml"))
}

pub(crate) fn config_dir() -> Result<PathBuf> {
    Ok(config_home()?.join("cozydot"))
}

pub(crate) fn config_home() -> Result<PathBuf> {
    xdg_home("XDG_CONFIG_HOME", ".config")
}

pub(crate) fn data_home() -> Result<PathBuf> {
    xdg_home("XDG_DATA_HOME", ".local/share")
}

pub(crate) fn state_home() -> Result<PathBuf> {
    xdg_home("XDG_STATE_HOME", ".local/state")
}

// replace $HOME with ~ for user-facing messages
pub(crate) fn shorten_home(path: &Path) -> Result<PathBuf> {
    Ok(path.strip_prefix(home()?).map_or_else(|_| path.to_path_buf(), |rel| Path::new("~").join(rel)))
}

/// Write `bytes` to `root/relative` with Unix permissions `mode`
pub(crate) fn write_file(root: &Path, relative: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    // create missing dirs & refuse symlinked ones so writes stay inside `root`
    if fs::symlink_metadata(root).is_ok_and(|meta| meta.file_type().is_symlink()) {
        bail!("refusing symlinked cozydot dir: {}", root.display());
    }
    fs::create_dir_all(root)?;
    let mut parent = root.to_path_buf();
    for component in relative.parent().unwrap_or(Path::new("")).components() {
        let Component::Normal(name) = component else { bail!("unsafe destination path") };
        parent.push(name);
        match fs::symlink_metadata(&parent) {
            Ok(meta) if meta.file_type().is_symlink() => bail!("refusing symlinked path: {}", parent.display()),
            Ok(meta) if !meta.is_dir() => bail!("refusing non-directory path: {}", parent.display()),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => fs::create_dir(&parent)?,
            Err(error) => return Err(error.into()),
        }
    }
    // write & sync beside the destination before publishing with rename
    let mut temp = tempfile::NamedTempFile::with_prefix_in(".cozydot.", &parent)?;
    temp.write_all(bytes)?;
    temp.as_file_mut().sync_all()?;
    temp.as_file_mut().set_permissions(fs::Permissions::from_mode(mode))?;
    temp.persist(root.join(relative))?;
    File::open(&parent)?.sync_all()?;
    Ok(())
}

fn xdg_home(variable: &str, default: &str) -> Result<PathBuf> {
    if let Some(path) = env::var_os(variable).filter(|path| !path.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    Ok(home()?.join(default))
}

pub(crate) fn home() -> Result<PathBuf> {
    env::var_os("HOME").map(PathBuf::from).context("HOME is not set")
}
