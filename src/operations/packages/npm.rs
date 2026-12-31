//! Install & update global npm packages through Bun

use std::fs;

use anyhow::{Context, Result};
use serde_json::Value;

use crate::{
    operations::{host, toolchains::bun},
    paths,
};

pub(crate) fn any_missing(packages: &[String]) -> Result<bool> {
    if bun::find_executable()?.is_none() {
        return Ok(!packages.is_empty());
    }
    for package in packages {
        if !is_installed(package)? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn install(packages: &[String]) -> Result<()> {
    let bun = bun::find_executable()?.context("npm install: managed bun is unavailable after install")?;
    let mut missing = Vec::new();
    for package in packages {
        if !is_installed(package)? {
            missing.push(package.as_str());
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    let mut args = vec!["install", "--global", "--trust", "--"];
    args.extend(missing);
    host::run("npm package install", &bun, args)?;
    Ok(())
}

pub(crate) fn update() -> Result<()> {
    let Some(bun) = bun::find_executable()? else { return Ok(()) };
    host::run("npm package update", &bun, ["update", "--global", "--trust"])?;
    Ok(())
}

fn is_installed(package: &str) -> Result<bool> {
    // split at the final @ so scoped names remain intact while versions/tags are ignored
    let name = package.rsplit_once('@').filter(|(name, _)| !name.is_empty()).map_or(package, |(name, _)| name);
    // read Bun's global manifest because `bun pm ls -g <pkg>` exits 0 for missing packages
    let manifest_path = paths::home()?.join(".bun/install/global/package.json");
    let text = match fs::read_to_string(&manifest_path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(error).with_context(|| format!("read Bun global manifest {}", manifest_path.display()));
        }
    };
    let manifest: Value = serde_json::from_str(&text)
        .with_context(|| format!("parse Bun global manifest {}", manifest_path.display()))?;
    Ok(manifest.get("dependencies").and_then(|deps| deps.get(name)).is_some())
}
