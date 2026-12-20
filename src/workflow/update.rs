//! Self-update & configured software update workflow

use super::{dotfiles, linux};
use crate::{
    config::{Config, Tools},
    operations::{
        desktop::fonts,
        host,
        packages::{apt, flatpak, homebrew, npm},
        self_update,
        toolchains::{fnm, go, rustup, uv},
    },
    platform::{Arch, Platform, PlatformIdentity},
    spinner::run,
};
use anyhow::{Context, Result};
use std::{os::unix::process::CommandExt, process::Command};

// set by `update` when it re-runs itself after installing a new binary
const SELF_UPDATED: &str = "COZYDOT_SELF_UPDATED";

/// Update cozydot, then configured software, then built-in dotfiles
pub fn update(config: &Config, platform: &Platform) -> Result<()> {
    crate::paths::home()?;
    // replace this process with the new binary so its built-in dotfiles & update logic run immediately
    if std::env::var_os(SELF_UPDATED).is_none() && self_update()? {
        let exe = std::env::current_exe()?;
        let mut command = Command::new(exe);
        command.args(std::env::args_os().skip(1));
        command.env(SELF_UPDATED, "1");
        let error = command.exec();
        return Err(error).context("run updated cozydot");
    }
    match platform.identity {
        PlatformIdentity::Macos => macos_update(config)?,
        PlatformIdentity::Linux { .. } => linux_update(config)?,
    }
    if config.tools.update {
        update_tools(&config.tools, platform.arch)?;
    }
    if config.fonts.update && !config.fonts.nerd.is_empty() {
        run("Updating", "Nerd Fonts", || fonts::apply(&config.fonts.nerd, true))?;
    }
    dotfiles(config, platform, &[])
}

fn linux_update(config: &Config) -> Result<()> {
    let flatpak = config.packages.linux.flatpak.update;
    let homebrew_update = config.packages.homebrew.update;
    let apt_prereqs = linux::apt_prereqs(config, flatpak, homebrew_update && linux::has_homebrew(config), false);
    let apt_upgrade = config.packages.linux.apt.update;
    let missing_prereqs = apt::any_missing(&apt_prereqs)?;
    let needs_apt = apt_upgrade.is_some() || missing_prereqs;
    let needs_go = config.tools.update && config.tools.go.is_some();
    if needs_apt || needs_go {
        host::validate_sudo("Linux sudo access")?;
    }
    if needs_apt {
        // refresh package metadata before upgrading / installing prerequisites
        run("Updating", "APT package metadata", apt::update)?;
    }
    if let Some(policy) = apt_upgrade {
        run("Upgrading", "APT packages", || apt::upgrade(policy))?;
    }
    if missing_prereqs {
        run("Installing", "APT prerequisites", || apt::install(&apt_prereqs))?;
    }
    if flatpak {
        run("Updating", "Flatpak apps", flatpak::update)?;
    }
    if homebrew_update {
        if !homebrew::is_installed()? {
            run("Installing", "Homebrew", homebrew::install)?;
        }
        run("Updating", "Homebrew packages", || homebrew::update_and_upgrade(true, true))?;
    }
    Ok(())
}

fn macos_update(config: &Config) -> Result<()> {
    let needs_go = config.tools.update && config.tools.go.is_some();
    if config.packages.homebrew.update || needs_go {
        host::validate_sudo("macOS sudo access")?;
    }
    if config.packages.homebrew.update {
        if !homebrew::is_installed()? {
            run("Installing", "Homebrew", homebrew::install)?;
        }
        run("Updating", "Homebrew packages", || homebrew::update_and_upgrade(true, true))?;
    }
    Ok(())
}

// update configured tools, installing missing installers first
fn update_tools(tools: &Tools, arch: Arch) -> Result<()> {
    if let Some(selector) = tools.rust.as_deref() {
        if !rustup::is_installed()? {
            run("Installing", "Rust toolchain", || rustup::install(selector))?;
        } else {
            run("Updating", "Rust toolchains", rustup::update_toolchains)?;
        }
    }
    if let Some(selector) = tools.node.as_deref() {
        if !fnm::is_installed()? {
            run("Installing", "fnm", fnm::install)?;
            run("Installing", "Node.js", || fnm::install_version(selector))?;
        } else {
            run("Updating", "Node.js", || fnm::install_version(selector))?;
        }
    }
    if tools.python.is_some() {
        if !uv::is_installed()? {
            run("Installing", "uv", uv::install)?;
        }
        run("Upgrading", "Python", uv::upgrade_py)?;
    }
    if tools.go.as_deref() == Some("latest") && !go::is_installed("latest", arch)? {
        run("Updating", "Go toolchain", || go::update_toolchain("latest", arch))?;
    }
    if !tools.npm.is_empty() && fnm::is_installed()? {
        run("Updating", "npm packages", npm::update)?;
    }
    Ok(())
}
