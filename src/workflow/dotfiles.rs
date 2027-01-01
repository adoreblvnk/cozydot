//! Dotfile linking, unlinking, built-in unpacking & source-directory resolution

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use rust_embed::Embed;
use sha2::{Digest, Sha256};

use crate::{
    config::Config,
    operations::{dotfiles as dotfiles_ops, host},
    paths,
    platform::Platform,
    spinner::run,
    style::WARNING,
};

#[derive(Embed)]
#[folder = "dotfiles/"]
struct Dotfiles;

/// Link configured dotfile packages / only `items`
pub fn dotfiles(config: &Config, platform: &Platform, items: &[String]) -> Result<()> {
    for (source_dir, packages) in dotfile_sources(&selected_packages(config, platform, items)?)? {
        run("Applying", "dotfiles", || dotfiles_ops::apply(&source_dir, &packages, config.dotfiles.replace))?;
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

/// Copy a built-in dotfile package into ~/.config/cozydot/dotfiles & link from there
pub fn override_package(config: &Config, platform: &Platform, package: &str) -> Result<()> {
    selected_packages(config, platform, &[package.to_owned()])?;
    let user_dir = paths::config_dir()?.join("dotfiles");
    let target = user_dir.join(package);
    ensure!(!target.exists(), "dotfiles override already exists at {}", paths::shorten_home(&target)?.display());
    let builtin_dir = unpack_dotfiles()?;
    let source = builtin_dir.join(package);
    ensure!(source.is_dir(), "dotfiles package {package:?} has no built-in default");
    host::require_cli("GNU Stow", "stow").context("dotfiles require GNU Stow")?;
    run("Overriding", &format!("dotfile {package}"), || {
        copy_dir(&source, &target)?;
        dotfiles_ops::unstow(&builtin_dir, &[package.to_owned()])?;
        dotfiles_ops::apply(&user_dir, &[package.to_owned()], config.dotfiles.replace)?;
        // remove the built-in copy so future updates do not warn on a leftover local edit
        fs::remove_dir_all(&source).with_context(|| format!("remove {}", source.display()))
    })
}

fn copy_dir(source_root: &Path, target_root: &Path) -> Result<()> {
    let mut pending = vec![source_root.to_path_buf()];
    while let Some(current) = pending.pop() {
        for entry in fs::read_dir(&current).with_context(|| format!("read {}", current.display()))? {
            let path = entry?.path();
            let meta = fs::symlink_metadata(&path)?;
            if meta.is_dir() {
                pending.push(path);
                continue;
            }
            let relative = path.strip_prefix(source_root)?;
            let bytes = fs::read(&path).with_context(|| format!("read {}", path.display()))?;
            let mode = std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o777;
            paths::write_file(target_root, relative, &bytes, mode)?;
        }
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
        sources.push((unpack_dotfiles()?, builtin));
    }
    Ok(sources)
}

// unpack built-in dotfiles into ~/.local/share/cozydot/dotfiles,
// updating unmodified packages on version change & leaving user-edited ones untouched
fn unpack_dotfiles() -> Result<PathBuf> {
    let root = paths::data_home()?.join("cozydot");
    let dir = root.join("dotfiles");
    let version = env!("CARGO_PKG_VERSION");
    // embedded files grouped by package
    let mut embedded: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for path in Dotfiles::iter() {
        let Some((package, _)) = path.split_once('/') else { continue };
        embedded.entry(package.to_owned()).or_default().push(path.into_owned());
    }
    // skip unpacking when this binary's version already unpacked every built-in package
    let current = fs::read_to_string(root.join("version")).is_ok_and(|text| text.trim() == version);
    if current && embedded.keys().all(|package| dir.join(package).is_dir()) {
        return Ok(dir);
    }
    let old_manifest = fs::read_to_string(root.join("manifest")).unwrap_or_default();
    let mut old = BTreeMap::new();
    for line in old_manifest.lines() {
        if let Some((hash, path)) = line.split_once("  ") {
            old.insert(path, hash);
        }
    }
    let mut manifest = BTreeMap::new();
    let mut stale = Vec::new();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            if !entry.path().is_dir() {
                continue;
            }
            let package = entry.file_name().to_string_lossy().into_owned();
            let on_disk = package_hashes(&dir, &package)?;
            let prefix = format!("{package}/");
            let mut recorded = BTreeMap::new();
            for (&path, &hash) in &old {
                if path.starts_with(&prefix) {
                    recorded.insert(path.to_owned(), hash.to_owned());
                }
            }
            // leave packages the user edited alone, only refresh ones matching our recorded hashes
            if on_disk != recorded {
                let builtin = paths::shorten_home(&dir.join(&package))?;
                let keep = format!("cozydot override {package}");
                let reset = format!("rm -rf {} && cozydot apply dotfiles {package}", builtin.display());
                let hint = format!("modified, skipped update\n  keep & share it: {keep}\n  reset it: {reset}");
                anstream::eprintln!("{WARNING}{package}:{WARNING:#} {hint}");
                manifest.extend(recorded);
                continue;
            }
            stale.push(package);
        }
    }
    // stow -D needs the old files, so unlink before removing them
    if !stale.is_empty() && host::has_executable_on_path("stow") {
        dotfiles_ops::unstow(&dir, &stale)?;
    }
    for package in &stale {
        let path = dir.join(package);
        fs::remove_dir_all(&path).with_context(|| format!("remove {}", path.display()))?;
    }
    for (package, files) in &embedded {
        if dir.join(package).exists() {
            continue;
        }
        for path in files {
            let bytes = Dotfiles::get(path).with_context(|| format!("missing embedded file {path}"))?.data;
            // mark scripts starting with #! executable, keep ordinary dotfiles 0644
            let mode = if bytes.starts_with(b"#!") { 0o755 } else { 0o644 };
            paths::write_file(&dir, Path::new(path), bytes.as_ref(), mode)?;
            manifest.insert(path.clone(), hex(&bytes));
        }
    }
    let lines: String = manifest.iter().map(|(path, hash)| format!("{hash}  {path}\n")).collect();
    paths::write_file(&root, Path::new("manifest"), lines.as_bytes(), 0o644)?;
    paths::write_file(&root, Path::new("version"), format!("{version}\n").as_bytes(), 0o644)?;
    Ok(dir)
}

// hash every unpacked file in `package` so future updates detect local edits before overwriting
fn package_hashes(dir: &Path, package: &str) -> Result<BTreeMap<String, String>> {
    let mut hashes = BTreeMap::new();
    let mut pending = vec![dir.join(package)];
    while let Some(current) = pending.pop() {
        for entry in fs::read_dir(&current).with_context(|| format!("read {}", current.display()))? {
            let path = entry?.path();
            if fs::symlink_metadata(&path)?.is_dir() {
                pending.push(path);
                continue;
            }
            let relative = path.strip_prefix(dir)?.to_string_lossy().into_owned();
            let bytes = fs::read(&path).with_context(|| format!("read {}", path.display()))?;
            hashes.insert(relative, hex(&bytes));
        }
    }
    Ok(hashes)
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}
