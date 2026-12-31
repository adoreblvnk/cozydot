//! Bundled presets & built-in dotfiles embedded in the binary

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Write},
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use clap::ValueEnum;
use rust_embed::Embed;
use sha2::{Digest, Sha256};

use crate::{operations::host, paths, style::WARNING};

#[derive(Embed)]
#[folder = "dotfiles/"]
pub(crate) struct Dotfiles;

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum Preset {
    Cli,
    Vm,
    None,
    Full,
}

impl Preset {
    pub fn yaml(self) -> &'static str {
        match self {
            Self::Cli => include_str!("../configs/presets/cli.yaml"),
            Self::Vm => include_str!("../configs/presets/vm.yaml"),
            Self::None => include_str!("../configs/presets/none.yaml"),
            Self::Full => include_str!("../configs/presets/full.yaml"),
        }
    }
}

/// Write `preset` as `config.yaml` unless it exists
pub fn use_preset(preset: Preset) -> Result<PathBuf> {
    let root = paths::config_dir()?;
    let path = root.join("config.yaml");
    ensure!(fs::symlink_metadata(&path).is_err(), "{} already exists, remove it first", path.display());
    write_file(&root, Path::new("config.yaml"), preset.yaml().as_bytes(), 0o644)?;
    Ok(path)
}

/// Unpack built-in dotfiles into `~/.local/share/cozydot/dotfiles`,
/// updating unmodified packages on version change & leaving user-edited ones untouched
pub fn unpack_dotfiles() -> Result<PathBuf> {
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
                let user = paths::shorten_home(&paths::config_dir()?.join("dotfiles"))?;
                let keep = format!("mv {} {}/", builtin.display(), user.display());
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
        crate::operations::dotfiles::unstow(&dir, &stale)?;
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
            write_file(&dir, Path::new(path), bytes.as_ref(), mode)?;
            manifest.insert(path.clone(), hex(&bytes));
        }
    }
    let lines: String = manifest.iter().map(|(path, hash)| format!("{hash}  {path}\n")).collect();
    write_file(&root, Path::new("manifest"), lines.as_bytes(), 0o644)?;
    write_file(&root, Path::new("version"), format!("{version}\n").as_bytes(), 0o644)?;
    Ok(dir)
}

/// Write `bytes` to `root/relative` with Unix permissions `mode`
pub(crate) fn write_file(root: &Path, relative: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    // create missing dirs & refuse symlinked ones so writes stay inside `root`
    if fs::symlink_metadata(root).is_ok_and(|meta| meta.file_type().is_symlink()) {
        bail!("refusing symlinked cozydot dir: {}", root.display());
    }
    fs::create_dir_all(root)?;
    let mut parent = root.to_path_buf();
    for component in relative.parent().unwrap_or(Path::new("")).components() {
        let Component::Normal(name) = component else { bail!("unsafe destination path") };
        parent.push(name);
        match fs::symlink_metadata(&parent) {
            Ok(meta) if meta.file_type().is_symlink() => bail!("refusing symlinked path: {}", parent.display()),
            Ok(meta) if !meta.is_dir() => bail!("refusing non-directory path: {}", parent.display()),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => fs::create_dir(&parent)?,
            Err(error) => return Err(error.into()),
        }
    }
    // write & sync beside the destination before publishing with rename
    let mut temp = tempfile::NamedTempFile::with_prefix_in(".cozydot.", &parent)?;
    temp.write_all(bytes)?;
    temp.as_file_mut().sync_all()?;
    temp.as_file_mut().set_permissions(fs::Permissions::from_mode(mode))?;
    temp.persist(root.join(relative))?;
    File::open(&parent)?.sync_all()?;
    Ok(())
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
