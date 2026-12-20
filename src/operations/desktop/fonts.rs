//! Download Nerd Font archives & refresh the Linux font cache

use anyhow::{Context, Result, bail};
use std::fs;

use super::super::host::{self, temp_path};
use crate::{paths, style::WARNING};

pub(crate) fn any_missing(families: &[String]) -> Result<bool> {
    if families.is_empty() {
        return Ok(false);
    }
    let parent = paths::home()?.join(if cfg!(target_os = "macos") { "Library/Fonts" } else { ".local/share/fonts" });
    for family in families {
        match fs::symlink_metadata(parent.join(family)) {
            Ok(metadata) if metadata.is_dir() => {}
            _ => return Ok(true),
        }
    }
    Ok(false)
}

pub(crate) fn apply(families: &[String], reinstall: bool) -> Result<()> {
    let parent = paths::home()?.join(if cfg!(target_os = "macos") { "Library/Fonts" } else { ".local/share/fonts" });
    fs::create_dir_all(&parent).context("create user font directory")?;
    if !fs::symlink_metadata(&parent)?.file_type().is_dir() {
        bail!("user font path is not a real directory: {}", parent.display());
    }
    let mut changed = false;
    for family in families {
        let destination = parent.join(family);
        let is_family_installed = match fs::symlink_metadata(&destination) {
            Ok(metadata) if metadata.is_dir() => true,
            Ok(_) => bail!("Nerd Font destination conflict at {}", destination.display()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => {
                return Err(error).context(format!("read Nerd Font destination metadata {}", destination.display()));
            }
        };
        if reinstall || !is_family_installed {
            let archive = temp_path("nerd-font", ".tar.xz")?;
            let archive_path = archive.to_string_lossy();
            let url = format!("https://github.com/ryanoasis/nerd-fonts/releases/latest/download/{family}.tar.xz");
            host::curl("Nerd Font archive download", &url, ["--proto", "=https", "--output", &archive_path])?;
            // replace the whole family so files removed upstream cannot survive reinstall
            let _ = fs::remove_dir_all(&destination);
            fs::create_dir_all(&destination).context("create font destination directory")?;
            let dest_path = destination.to_string_lossy();
            host::run("Nerd Font archive extraction", "tar", ["-xJf", &archive_path, "-C", &dest_path])?;
            changed = true;
        }
    }
    // macOS discovers user fonts directly while Linux requires a fontconfig refresh
    if changed && !cfg!(target_os = "macos") {
        let refresh = host::run("Nerd Font cache refresh", "fc-cache", ["--force", &parent.to_string_lossy()]);
        if let Err(error) = refresh {
            anstream::eprintln!("{WARNING}warning:{WARNING:#} failed to refresh font cache: {error}");
        }
    }
    Ok(())
}
