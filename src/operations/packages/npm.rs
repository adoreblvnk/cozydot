//! Install & update global npm packages through fnm

use anyhow::{Context, Result};

use crate::operations::{host, toolchains::fnm};

pub(crate) fn any_missing(packages: &[String]) -> Result<bool> {
    let Some(fnm) = fnm::find_executable()? else { return Ok(!packages.is_empty()) };
    for package in packages {
        if !is_installed(&fnm, package)? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn install(packages: &[String]) -> Result<()> {
    let fnm = fnm::find_executable()?.context("npm install: managed fnm is unavailable after install")?;
    let mut missing = Vec::new();
    for package in packages {
        if !is_installed(&fnm, package)? {
            missing.push(package.as_str());
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    let mut args = vec!["exec", "--using=default", "--"];
    args.extend(["npm", "install", "--global", "--dangerously-allow-all-scripts", "--"]);
    args.extend(missing);
    host::run("npm package install", &fnm, args)?;
    Ok(())
}

fn is_installed(fnm: &str, package: &str) -> Result<bool> {
    // split at the final @ so scoped names remain intact while versions/tags are ignored
    let name = package.rsplit_once('@').map_or(package, |(name, _)| name);
    let name = if name.is_empty() { package } else { name };
    let args = ["exec", "--using=default", "--", "npm", "list", "--global", "--depth=0", "--", name];
    Ok(host::output(fnm, args)?.status.success())
}

pub(crate) fn update() -> Result<()> {
    let Some(fnm) = fnm::find_executable()? else { return Ok(()) };
    let args = ["exec", "--using=default", "--", "npm", "update", "--global", "--dangerously-allow-all-scripts"];
    host::run("npm package update", &fnm, args)?;
    Ok(())
}
