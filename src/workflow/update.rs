//! Self-update & configured software update workflow

use std::{os::unix::process::CommandExt, process::Command};

use anyhow::{Context, Result};

use super::{dotfiles, linux};
use crate::{
    config::{Config, Tools},
    operations::{
        desktop::fonts,
        host,
        packages::{apt, flatpak, homebrew},
        toolchains::{bun, go, rustup, uv},
    },
    platform::{Arch, Platform, PlatformIdentity},
    spinner::run,
    style::STATUS,
};

// set by `update` when it re-runs itself after installing a new binary
const SELF_UPDATED: &str = "COZYDOT_SELF_UPDATED";

/// Update cozydot, then configured software, then built-in dotfiles
pub fn update(config: &Config, platform: &Platform) -> Result<()> {
    crate::paths::home()?;
    // replace this process with the new binary so its built-in dotfiles & update logic run immediately
    if std::env::var_os(SELF_UPDATED).is_none() && self_update()? {
        let mut command = Command::new(std::env::current_exe()?);
        command.args(std::env::args_os().skip(1));
        command.env(SELF_UPDATED, "1");
        return Err(command.exec()).context("run updated cozydot");
    }
    match platform.identity {
        PlatformIdentity::Macos => {
            let go_update = config.tools.go.as_ref().is_some_and(|tool| tool.update && tool.version.is_some());
            if config.packages.homebrew.update || go_update {
                host::validate_sudo("macOS sudo access")?;
            }
        }
        PlatformIdentity::Linux { .. } => linux_update(config)?,
    }
    if config.packages.homebrew.update {
        if !homebrew::is_installed()? {
            run("Installing", "Homebrew", homebrew::install)?;
        }
        run("Updating", "Homebrew packages", || homebrew::update_and_upgrade(true, true))?;
    }
    update_tools(&config.tools, platform.arch)?;
    if config.fonts.update && !config.fonts.nerd.is_empty() {
        run("Updating", "Nerd Fonts", || fonts::apply(&config.fonts.nerd, true))?;
    }
    dotfiles(config, platform, &[])
}

/// Install the latest release from GitHub Releases
pub fn self_update() -> Result<bool> {
    let mut builder = self_update::backends::github::Update::configure();
    builder.repo_owner("adoreblvnk");
    builder.repo_name("cozydot");
    builder.bin_name("cozydot");
    builder.unattended();
    builder.show_download_progress(true);
    builder.current_version(env!("CARGO_PKG_VERSION"));
    let status = builder.build()?.update()?;
    if status.is_up_to_date() {
        anstream::eprintln!("{STATUS}✓{STATUS:#} cozydot is already up to date (v{})", status.version());
    } else {
        anstream::eprintln!("{STATUS}✓{STATUS:#} Updated cozydot to v{}", status.version());
    }
    Ok(!status.is_up_to_date())
}

fn linux_update(config: &Config) -> Result<()> {
    let flatpak = config.packages.linux.flatpak.update;
    let homebrew_update = config.packages.homebrew.update;
    let apt_prereqs = linux::apt_prereqs(config, flatpak, homebrew_update && linux::has_homebrew(config), false);
    let apt_upgrade = config.packages.linux.apt.update;
    let missing_prereqs = apt::any_missing(&apt_prereqs)?;
    let needs_apt = apt_upgrade.is_some() || missing_prereqs;
    let go_update = config.tools.go.as_ref().is_some_and(|tool| tool.update && tool.version.is_some());
    if needs_apt || go_update {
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
    Ok(())
}

// update configured tools with updates enabled, installing missing installers first
fn update_tools(tools: &Tools, arch: Arch) -> Result<()> {
    if let Some(rust) = &tools.rust
        && rust.update
        && let Some(selector) = rust.version.as_deref()
    {
        if !rustup::is_installed()? {
            run("Installing", "Rust toolchain", || rustup::install(selector))?;
        } else {
            run("Updating", "Rust toolchains", rustup::update)?;
        }
    }
    if let Some(bun_cfg) = &tools.bun
        && bun_cfg.enabled
        && (bun_cfg.update || (bun_cfg.update_packages && !bun_cfg.packages.is_empty()))
    {
        if bun::find_executable()?.is_none() {
            run("Installing", "Bun", bun::install)?;
        } else if bun_cfg.update {
            run("Updating", "Bun", bun::update)?;
        }
        if bun_cfg.update_packages && !bun_cfg.packages.is_empty() {
            run("Updating", "Bun packages", bun::update_packages)?;
        }
    }
    if let Some(python) = &tools.python
        && python.update
        && python.version.is_some()
    {
        if !uv::is_installed()? {
            run("Installing", "uv", uv::install)?;
        }
        run("Upgrading", "Python", uv::upgrade_python)?;
    }
    if let Some(go_cfg) = &tools.go
        && go_cfg.update
        && go_cfg.version.as_deref() == Some("latest")
        && !go::is_installed("latest", arch)?
    {
        run("Updating", "Go toolchain", || go::update("latest", arch))?;
    }
    Ok(())
}
