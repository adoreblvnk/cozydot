//! macOS-specific apply stages

use anyhow::{Result, ensure};

use crate::{
    config::{Config, MacosDesktop},
    operations::{desktop::macos as macos_defaults, host},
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

pub(super) fn desktop(config: &Config) -> Result<()> {
    let theme = config.desktop.as_ref().and_then(|desktop| desktop.theme);
    let desktop_config = config.desktop.as_ref().and_then(|desktop| desktop.macos.as_ref());
    if theme.is_some() || desktop_config.is_some_and(MacosDesktop::has_intent) {
        run("Writing", "macOS defaults", || macos_defaults::write_defaults(theme, desktop_config))?;
    }
    Ok(())
}
