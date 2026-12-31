//! Install & update Bun

use anyhow::{Context, Result, ensure};

use crate::{
    operations::host::{self, is_regular_executable, path_program, shell::append_shell_rc, temp_path},
    paths,
    style::WARNING,
};

const BUN_INIT: &str = r#"export BUN_INSTALL="$HOME/.bun"
export PATH="$BUN_INSTALL/bin:$PATH""#;

pub fn is_installed() -> Result<bool> {
    Ok(find_executable()?.is_some())
}

pub(crate) fn is_version_installed(selector: &str) -> Result<bool> {
    let Some(bun) = find_executable()? else { return Ok(false) };
    if selector == "latest" {
        return Ok(true);
    }
    let output = host::output(&bun, ["--version"])?;
    Ok(output.status.success() && std::str::from_utf8(&output.stdout).unwrap_or("").trim() == selector)
}

pub fn install(selector: &str) -> Result<()> {
    let bun_path = paths::home()?.join(".bun/bin/bun");
    let installer = temp_path("bun-install", "")?;
    let path = installer.to_str().context("bun installer path is not UTF-8")?;
    host::curl("Bun installer download", "https://bun.com/install", ["--output", path])?;
    // set SHELL=sh so the installer skips profile edits and cozydot owns the shell snippet
    if selector == "latest" {
        host::run("Bun install", "env", ["SHELL=sh", "bash", path])?;
    } else {
        let tag = format!("bun-v{selector}");
        host::run("Bun install", "env", ["SHELL=sh", "bash", path, &tag])?;
    }
    ensure!(is_regular_executable(&bun_path), "Bun installer did not publish executable {}", bun_path.display());
    append_shell_rc(BUN_INIT)
}

pub(crate) fn update(selector: &str) -> Result<()> {
    if selector != "latest" {
        anstream::eprintln!(
            "{WARNING}warning:{WARNING:#} skipping Bun update because tools.bun is pinned to an exact version"
        );
        return Ok(());
    }
    let bun = find_executable()?.context("Bun update: managed bun is unavailable after install")?;
    host::run("Bun update", &bun, ["upgrade"])?;
    Ok(())
}

pub(crate) fn find_executable() -> Result<Option<String>> {
    let managed = paths::home()?.join(".bun/bin/bun");
    if is_regular_executable(&managed) {
        return path_program(&managed, "managed bun executable path").map(Some);
    }
    Ok(None)
}
