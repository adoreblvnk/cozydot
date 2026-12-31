//! Link, back up & unlink dotfile packages via GNU Stow

use std::{fs, os::unix::fs::PermissionsExt, path::Path, path::PathBuf};

use anyhow::{Context, Result, bail, ensure};

use super::host;
use crate::paths;

pub(crate) fn apply(stow_dir: &Path, packages: &[String], replace: bool) -> Result<()> {
    let context = || format!("canonicalize stow directory {}", stow_dir.display());
    let stow_dir = fs::canonicalize(stow_dir).with_context(context)?;
    if !fs::symlink_metadata(&stow_dir)?.file_type().is_dir() {
        bail!("stow directory is not a directory: {}", stow_dir.display());
    }

    for package in packages {
        let context = || format!("dotfiles package {package:?} does not exist");
        let metadata = fs::symlink_metadata(stow_dir.join(package)).with_context(context)?;
        ensure!(metadata.file_type().is_dir(), "dotfiles package {package:?} is not a real directory");
    }

    host::require_cli("GNU Stow", "stow").context("dotfiles require GNU Stow")?;
    let home = paths::home()?;
    let stow_path = stow_dir.to_str().context("stow directory path is not UTF-8")?;
    let home_path = home.to_str().context("home directory path is not UTF-8")?;
    // --no-folding creates file symlinks instead of dir symlinks so app state doesn't pollute the dotfiles dir
    let mut args = vec!["--no-folding", "--dir", stow_path, "--target", home_path];
    if !replace {
        // simulate first so conflicts fail before Stow mutates the home directory
        let mut check_args = args.clone();
        check_args.push("--simulate");
        check_args.extend(packages.iter().map(String::as_str));
        host::run("stow package check", "stow", check_args)?;
    }

    let mut conflicts = Vec::new();
    if replace {
        for package in packages {
            collect_conflicts(stow_dir.join(package), home.clone(), package, &mut conflicts)?;
        }
        // back up each target once when multiple Stow packages claim it
        conflicts.sort_by(|left, right| left.1.cmp(&right.1));
        conflicts.dedup_by(|left, right| left.1 == right.1);
        if !conflicts.is_empty() {
            let context = "dotfiles backup timestamp is before the Unix epoch";
            let elapsed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).context(context)?;
            let backup_dir = paths::state_home()?.join("cozydot/dotfile-backups");
            let backup_root = backup_dir.join(format!("{}-{}", elapsed.as_nanos(), std::process::id()));
            for (package, conflict) in &conflicts {
                let context = || format!("dotfiles conflict escaped the home directory: {}", conflict.display());
                let relative = conflict.strip_prefix(&home).with_context(context)?;
                let backup = backup_root.join(package).join(relative);
                let parent = backup.parent().context("dotfiles backup has no parent")?;
                fs::create_dir_all(parent).context("create dotfiles backup directory")?;
                // rename requires HOME & XDG_STATE_HOME on the same filesystem
                let context = || format!("move dotfiles conflict {} to {}", conflict.display(), backup.display());
                fs::rename(conflict, &backup).with_context(context)?;
            }
        }
    }

    if packages.iter().any(|package| package == "gnupg") {
        // ensure ~/.gnupg exists as a real directory with 0700 permissions before Stow links into it
        let target = home.join(".gnupg");
        fs::create_dir_all(&target).context("create GnuPG home")?;
        if !fs::symlink_metadata(&target)?.file_type().is_dir() {
            bail!("GnuPG home is not a real directory: {}", target.display());
        }
        fs::set_permissions(&target, fs::Permissions::from_mode(0o700)).context("secure GnuPG home")?;
    }
    args.extend(packages.iter().map(String::as_str));
    host::run("stow package install", "stow", args)?;
    Ok(())
}

/// Remove Stow symlinks from $HOME without copying them back (used by bundle refresh before overwriting built-in packages)
pub(crate) fn unstow(stow_dir: &Path, packages: &[String]) -> Result<()> {
    let home = paths::home()?;
    let stow_path = stow_dir.to_str().context("stow directory path is not UTF-8")?;
    let home_path = home.to_str().context("home directory path is not UTF-8")?;
    let mut args = vec!["--no-folding", "--dir", stow_path, "--target", home_path, "-D"];
    args.extend(packages.iter().map(String::as_str));
    host::run("stow package removal", "stow", args)?;
    Ok(())
}

/// Replace Stow symlinks in $HOME with standalone copies so cozydot stops managing them
pub(crate) fn unlink(stow_dir: &Path, packages: &[String]) -> Result<()> {
    let context = || format!("canonicalize stow directory {}", stow_dir.display());
    let stow_dir = fs::canonicalize(stow_dir).with_context(context)?;
    if !fs::symlink_metadata(&stow_dir)?.file_type().is_dir() {
        bail!("stow directory is not a directory: {}", stow_dir.display());
    }
    let home = paths::home()?;
    for package in packages {
        let package_dir = stow_dir.join(package);
        if fs::symlink_metadata(&package_dir).is_ok_and(|metadata| metadata.file_type().is_dir()) {
            replace_links_with_copies(package_dir, home.clone())?;
        }
    }
    Ok(())
}

// find existing files in $HOME that would block Stow from creating its symlinks (ignoring files already linked to `source`)
fn collect_conflicts(
    root_source: PathBuf,
    root_target: PathBuf,
    package: &str,
    conflicts: &mut Vec<(String, PathBuf)>,
) -> Result<()> {
    let mut pending = vec![(root_source, root_target)];
    while let Some((source, target)) = pending.pop() {
        let context = || format!("read dotfiles source metadata {}", source.display());
        let source_metadata = fs::symlink_metadata(&source).with_context(context)?;
        let target_is_dir = fs::symlink_metadata(&target).is_ok_and(|metadata| metadata.file_type().is_dir());
        // when both source & target are real directories, walk inside to check individual files
        if source_metadata.file_type().is_dir() && target_is_dir {
            let mut entries = fs::read_dir(&source)?.collect::<std::io::Result<Vec<_>>>()?;
            entries.sort_by_key(std::fs::DirEntry::file_name);
            for entry in entries.into_iter().rev() {
                pending.push((entry.path(), target.join(entry.file_name())));
            }
            continue;
        }
        let file_type = source_metadata.file_type();
        let supported = file_type.is_dir() || file_type.is_file() || file_type.is_symlink();
        ensure!(supported, "unsupported dotfiles source type at {}", source.display());
        // anything already at `target` that doesn't point to `source` must be backed up before Stow runs
        match fs::symlink_metadata(&target) {
            Ok(_) if !same_file::is_same_file(&target, &source).unwrap_or(false) => {
                conflicts.push((package.to_owned(), target))
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context("read dotfile destination metadata"),
        }
    }
    Ok(())
}

// walk a package directory & replace any Stow symlinks in $HOME with real standalone copies
fn replace_links_with_copies(root_source: PathBuf, root_target: PathBuf) -> Result<()> {
    let mut pending = vec![(root_source, root_target, false)];
    while let Some((source, target, unfolded)) = pending.pop() {
        let context = || format!("read dotfiles source metadata {}", source.display());
        let source_meta = fs::symlink_metadata(&source).with_context(context)?;
        if source_meta.file_type().is_dir() {
            // a folded directory symlink points the whole dir at the repo, so replace it with a real dir first
            let is_folded = is_symlink_to(&target, &source);
            if is_folded {
                fs::remove_file(&target)?;
            }
            if unfolded || is_folded {
                fs::create_dir_all(&target)?;
                fs::set_permissions(&target, source_meta.permissions())?;
            }
            if unfolded || is_folded || fs::symlink_metadata(&target).is_ok_and(|m| m.file_type().is_dir()) {
                let mut entries = fs::read_dir(&source)?.collect::<std::io::Result<Vec<_>>>()?;
                entries.sort_by_key(fs::DirEntry::file_name);
                for entry in entries.into_iter().rev() {
                    pending.push((entry.path(), target.join(entry.file_name()), unfolded || is_folded));
                }
            }
            continue;
        }
        if unfolded || is_symlink_to(&target, &source) {
            // stage a real copy beside the symlink & swap it into place while keeping file permissions
            let parent = target.parent().context("dotfile target has no parent")?;
            let stage_ctx = || format!("create staging file beside {}", target.display());
            let temp = tempfile::NamedTempFile::new_in(parent).with_context(stage_ctx)?;
            fs::copy(&source, temp.path()).with_context(|| format!("copy dotfile to {}", target.display()))?;
            temp.persist(&target).with_context(|| format!("replace dotfile symlink at {}", target.display()))?;
        }
    }
    Ok(())
}

fn is_symlink_to(target: &Path, source: &Path) -> bool {
    let Ok(metadata) = fs::symlink_metadata(target) else { return false };
    metadata.file_type().is_symlink() && same_file::is_same_file(target, source).unwrap_or(false)
}
