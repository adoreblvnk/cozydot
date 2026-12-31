//! Hint at a missing git identity & disable signing when no gpg key exists

use std::fs;

use anyhow::{Context, Result};

use crate::{
    operations::host::{self, has_executable_on_path},
    paths,
    style::WARNING,
};

/// Print a hint when git has no user.email & turn off signing once when gpg has no secret key
/// Failures only warn
pub(crate) fn check() -> Result<()> {
    if !has_executable_on_path("git") {
        return Ok(());
    }
    if let Err(error) = check_git() {
        anstream::eprintln!("{WARNING}warning:{WARNING:#} git identity check failed: {error:#}");
    }
    Ok(())
}

fn check_git() -> Result<()> {
    let dir = paths::config_dir()?;
    let local = dir.join("gitconfig.local");
    let email = host::output("git", ["config", "user.email"])?;
    if String::from_utf8_lossy(&email.stdout).trim().is_empty() {
        let shown = paths::shorten_home(&local)?;
        let hint = format!("git config --file {} user.email \"you@example.com\"", shown.display());
        anstream::eprintln!("{WARNING}!{WARNING:#} git identity not set: {hint}");
    }
    if !has_executable_on_path("gpg") {
        return Ok(());
    }
    let keys = host::output("gpg", ["--list-secret-keys"])?;
    if keys.status.success() && !keys.stdout.trim_ascii().is_empty() {
        return Ok(());
    }
    let file = local.to_str().context("gitconfig.local path is not UTF-8")?;
    // `--get` exits 1 when the key is unset
    if host::output("git", ["config", "--file", file, "--get", "commit.gpgsign"])?.status.success() {
        return Ok(());
    }
    fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    for key in ["commit.gpgsign", "tag.gpgsign"] {
        host::run(&format!("disable {key}"), "git", ["config", "--file", file, key, "false"])?;
    }
    Ok(())
}
