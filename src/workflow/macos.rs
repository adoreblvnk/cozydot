//! macOS-specific apply stages

use anyhow::{Result, ensure};

use crate::{
    config::{Config, MacosDesktop},
    operations::{desktop::macos as macos_defaults, host, packages::homebrew},
    spinner::run,
};

pub(super) fn system(config: &Config) -> Result<()> {
    if !config.system.macos.xcode.command_line_tools {
        return Ok(());
    }
    let installed = host::output("xcode-select", ["-p"]).is_ok_and(|output| output.status.success());
    let msg = "Command Line Tools for Xcode are not installed, run `xcode-select --install` & re-run `cozydot apply`";
    ensure!(installed, "{msg}");
    Ok(())
}

pub(super) fn packages(config: &Config) -> Result<()> {
    let macos_homebrew = &config.packages.macos.homebrew;
    let mut formulae = config.packages.homebrew.formulae.clone();
    formulae.extend_from_slice(&macos_homebrew.formulae);
    let mut casks = config.packages.homebrew.casks.clone();
    casks.extend_from_slice(&macos_homebrew.casks);
    // dotfiles require Stow even when it is absent from configured formulae
    if !formulae.iter().any(|formula| formula == "stow") {
        formulae.push("stow".into());
    }
    // install Homebrew & Stow before applying package-backed user configuration
    if !homebrew::is_installed()? {
        run("Installing", "Homebrew", homebrew::install)?;
    }
    if homebrew::any_missing(&formulae, &casks)? {
        run("Installing", "Homebrew packages", || homebrew::install_packages(&formulae, &casks))?;
    }
    Ok(())
}

pub(super) fn desktop(config: &Config) -> Result<()> {
    let theme = config.desktop.as_ref().and_then(|desktop| desktop.theme);
    let desktop_config = config.desktop.as_ref().and_then(|desktop| desktop.macos.as_ref());
    if theme.is_some() || desktop_config.is_some_and(MacosDesktop::has_intent) {
        run("Writing", "macOS defaults", || macos_defaults::write_defaults(theme, desktop_config))?;
    }
    Ok(())
}
