//! Dotfile linking, unlinking & source-directory resolution

use crate::{config::Config, operations::dotfiles as dotfiles_ops, paths, platform::Platform, spinner::run};
use anyhow::{Result, ensure};
use std::path::PathBuf;

/// Link configured dotfile packages / only `items`
pub fn dotfiles(config: &Config, platform: &Platform, items: &[String]) -> Result<()> {
    let replace = config.dotfiles.replace;
    for (source_dir, packages) in dotfile_sources(&selected_packages(config, platform, items)?)? {
        run("Applying", "dotfiles", || dotfiles_ops::apply(&source_dir, &packages, replace))?;
    }
    Ok(())
}

/// Copy configured dotfile packages / only `items` into $HOME & stop managing them
pub fn unlink(config: &Config, platform: &Platform, items: &[String]) -> Result<()> {
    for (source_dir, packages) in dotfile_sources(&selected_packages(config, platform, items)?)? {
        run("Unlinking", "dotfiles", || dotfiles_ops::unlink(&source_dir, &packages))?;
    }
    let backups = crate::paths::state_home()?.join("cozydot/dotfile-backups");
    if backups.is_dir() {
        eprintln!("note: files cozydot replaced earlier are in {}", crate::paths::shorten_home(&backups)?.display());
    }
    Ok(())
}

// filter configured dotfile packages when the user passes item names to apply / unlink
pub(super) fn selected_packages(config: &Config, platform: &Platform, items: &[String]) -> Result<Vec<String>> {
    let packages = config.dotfiles.packages(platform);
    if items.is_empty() {
        return Ok(packages);
    }
    for item in items {
        ensure!(packages.contains(item), "dotfiles package {item:?} is not configured for this platform");
    }
    Ok(items.to_vec())
}

// Stow takes 1 source directory (-d) per run, so split packages into user overrides (~/.config/cozydot/dotfiles) & built-in defaults (~/.local/share/cozydot/dotfiles)
fn dotfile_sources(packages: &[String]) -> Result<Vec<(PathBuf, Vec<String>)>> {
    if packages.is_empty() {
        return Ok(Vec::new());
    }
    paths::home()?;
    let user_dir = paths::config_dir()?.join("dotfiles");
    let mut user = Vec::new();
    let mut builtin = Vec::new();
    for package in packages {
        if user_dir.join(package).is_dir() {
            user.push(package.clone());
        } else {
            builtin.push(package.clone());
        }
    }
    let mut sources = Vec::new();
    if !user.is_empty() {
        sources.push((user_dir, user));
    }
    if !builtin.is_empty() {
        sources.push((crate::bundle::unpack_dotfiles()?, builtin));
    }
    Ok(sources)
}
