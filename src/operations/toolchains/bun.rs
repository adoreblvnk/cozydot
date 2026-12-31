//! Install, update & manage global packages via Bun

use std::fs;

use anyhow::{Context, Result, ensure};
use serde_json::Value;

use crate::{
    operations::host::{self, is_regular_executable, path_program, shell::append_shell_rc, temp_path},
    paths,
};

const BUN_INIT: &str = "export BUN_INSTALL=\"$HOME/.bun\"\nexport PATH=\"$BUN_INSTALL/bin:$PATH\"";

pub(crate) fn find_executable() -> Result<Option<String>> {
    let bun = paths::home()?.join(".bun/bin/bun");
    if is_regular_executable(&bun) {
        return path_program(&bun, "managed bun executable path").map(Some);
    }
    Ok(None)
}

pub fn install() -> Result<()> {
    let installer = temp_path("bun-install", "")?;
    let path = installer.to_str().context("bun installer path is not UTF-8")?;
    host::curl("Bun installer download", "https://bun.com/install", ["--output", path])?;
    // set SHELL=sh so the installer skips profile edits and cozydot owns the shell snippet
    host::run("Bun install", "env", ["SHELL=sh", "bash", path])?;
    ensure!(find_executable()?.is_some(), "Bun installer did not publish ~/.bun/bin/bun");
    append_shell_rc(BUN_INIT)
}

pub(crate) fn update() -> Result<()> {
    let bun = find_executable()?.context("Bun update: managed bun is unavailable")?;
    host::run("Bun update", &bun, ["upgrade"])?;
    Ok(())
}

pub(crate) fn missing_packages(packages: &[String]) -> Result<Vec<&str>> {
    let mut missing = Vec::new();
    let manifest = paths::home()?.join(".bun/install/global/package.json");
    let deps = match fs::read_to_string(&manifest) {
        Ok(text) => serde_json::from_str::<Value>(&text).with_context(|| format!("parse {}", manifest.display()))?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Value::Null,
        Err(err) => return Err(err).with_context(|| format!("read {}", manifest.display())),
    };
    for package in packages {
        // split at the final @ so scoped names remain intact while versions/tags are ignored
        let name = package.rsplit_once('@').filter(|(n, _)| !n.is_empty()).map_or(package.as_str(), |(n, _)| n);
        if deps["dependencies"].get(name).is_none() {
            missing.push(package.as_str());
        }
    }
    Ok(missing)
}

pub(crate) fn install_packages(packages: &[&str]) -> Result<()> {
    let bun = find_executable()?.context("Bun package install: managed bun is unavailable")?;
    let mut args = vec!["install", "--global", "--trust", "--"];
    args.extend(packages);
    host::run("Bun package install", &bun, args)?;
    Ok(())
}

pub(crate) fn update_packages() -> Result<()> {
    let Some(bun) = find_executable()? else { return Ok(()) };
    host::run("Bun package update", &bun, ["update", "--global", "--trust"])?;
    Ok(())
}
