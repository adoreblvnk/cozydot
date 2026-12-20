//! Install direct .deb packages & standalone executables

use crate::config::{BinaryFormat, BinaryPackage};
use crate::operations::host::{self, temp_path};
use crate::paths;
use anyhow::{Context, Result};
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

pub(crate) mod appimage;

pub(crate) fn is_installed(package: &BinaryPackage) -> Result<bool> {
    Ok(match package.format {
        BinaryFormat::Deb => host::has_executable_on_path(&package.name),
        BinaryFormat::Executable => host::is_regular_executable(&executable_path(package)?),
    })
}

pub(crate) fn install(package: &BinaryPackage, url: &str) -> Result<()> {
    match package.format {
        BinaryFormat::Deb => {
            let temp = temp_path(&package.name, ".deb")?;
            let temp_path = temp.to_str().context("deb package temp path is not UTF-8")?;
            host::curl("download binary package", url, ["--output", temp_path])?;
            let args = ["DEBIAN_FRONTEND=noninteractive", "apt-get", "install", "-y", "-qq", "--", temp_path];
            host::run("Deb package install", "sudo", args)?;
            Ok(())
        }
        BinaryFormat::Executable => install_executable(&executable_path(package)?, url),
    }
}

fn executable_path(package: &BinaryPackage) -> Result<PathBuf> {
    Ok(paths::home()?.join(".local/bin").join(&package.name))
}

// download a standalone binary into ~/.local/bin, mark it executable & rename it into place
fn install_executable(destination: &std::path::Path, url: &str) -> Result<()> {
    let parent = destination.parent();
    let parent = parent.with_context(|| format!("executable destination has no parent: {}", destination.display()))?;
    fs::create_dir_all(parent).context("create executable destination directory")?;
    // download to a temp file in the same directory so incomplete downloads never appear at the final path
    let temp = tempfile::NamedTempFile::new_in(parent).context("create temporary executable")?;
    host::curl("download executable", url, ["--output".as_ref(), temp.path().as_os_str()])?;
    temp.as_file().set_permissions(fs::Permissions::from_mode(0o755)).context("make executable executable")?;
    temp.persist(destination).with_context(|| format!("install executable at {}", destination.display()))?;
    Ok(())
}
