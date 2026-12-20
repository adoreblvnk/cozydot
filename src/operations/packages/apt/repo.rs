//! Add signed 3rd-party APT repositories & Debian non-free components

use crate::config::AptRepoConfig;
use crate::operations::host::{self, privileged_file, temp_path};
use crate::platform::Arch;
use anyhow::{Context, Result, ensure};
use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
};

const SOURCES_DIR: &str = "/etc/apt/sources.list.d";

pub struct AptRepo {
    key_url: String,
    source_uri: String,
    arch: Arch,
    suite: String,
    components: Vec<String>,
    key_path: PathBuf,
    source_list_path: PathBuf,
}

impl AptRepo {
    pub fn new(config: &AptRepoConfig, source_uri: String, suite: String, arch: Arch) -> Self {
        let source_list_path = PathBuf::from(format!("{SOURCES_DIR}/{}.sources", config.name));
        Self {
            key_url: config.key_url.clone(),
            source_uri,
            arch,
            suite,
            components: config.components.clone(),
            key_path: PathBuf::from(&config.key_path),
            source_list_path,
        }
    }
    pub fn render_source(&self) -> String {
        format!(
            "Types: deb\nURIs: {}\nSuites: {}\nComponents: {}\nArchitectures: {}\nSigned-By: {}\n",
            self.source_uri,
            self.suite,
            self.components.join(" "),
            self.arch.debian(),
            self.key_path.display(),
        )
    }
}

pub(crate) fn add(repo: &AptRepo) -> Result<()> {
    let downloaded = temp_path("repo-key-download", "")?;
    let downloaded_path = downloaded.to_str().context("downloaded repo key path is not UTF-8")?;
    host::curl("repo key download", &repo.key_url, ["--tlsv1.2", "--output", downloaded_path])?;

    let binary_keyring = temp_path("repo-key-binary", ".gpg")?;
    let key_path = binary_keyring.to_str().context("binary keyring path is not UTF-8")?;
    // gpg creates a missing ~/.gnupg with 0700 permissions
    let args = ["--batch", "--yes", "--output", key_path, "--dearmor", downloaded_path];
    host::run("repo key conversion", "gpg", args)?;

    // verify the downloaded file actually contains a GPG public key
    let no_default = "--no-default-keyring";
    let args = ["--batch", no_default, "--keyring", key_path, "--with-colons", "--list-keys"];
    let key_list = host::run("repo key validation", "gpg", args)?;
    let mut lines = key_list.stdout.split(|byte| *byte == b'\n');
    let public_key = lines.any(|line| line.strip_prefix(b"pub:").is_some_and(|fields| !fields.is_empty()));
    ensure!(public_key, "repo key validation found no public key");

    // .asc key paths stay plain-text armored while .gpg paths use binary keyrings
    let key = if repo.key_path.extension() == Some(OsStr::new("asc")) {
        fs::read(&downloaded).context("read downloaded repo key")?
    } else {
        fs::read(&binary_keyring).context("read dearmored repo key")?
    };
    let source = repo.render_source().into_bytes();

    privileged_file::write(&repo.key_path, &key, "APT repo key write")?;
    privileged_file::write(&repo.source_list_path, &source, "APT repo source write")
}

pub(crate) mod debian_components {
    use super::*;

    const DEB822_SOURCE: &str = "/etc/apt/sources.list.d/debian.sources";
    const LEGACY_SOURCE: &str = "/etc/apt/sources.list";
    const COMPONENTS: [&str; 3] = ["contrib", "non-free", "non-free-firmware"];

    pub(crate) fn add(codename: &str) -> Result<()> {
        for directory in ["/etc/apt", "/etc/apt/sources.list.d"] {
            let metadata = fs::symlink_metadata(directory).with_context(|| format!("read {directory} metadata"))?;
            ensure!(!metadata.is_symlink() && metadata.is_dir(), "APT directory must be a real directory: {directory}");
        }

        if !Path::new(DEB822_SOURCE).exists() && Path::new(LEGACY_SOURCE).exists() {
            let content = format!(
                "Types: deb\n\
                 URIs: http://deb.debian.org/debian\n\
                 Suites: {codename} {codename}-updates\n\
                 Components: main contrib non-free non-free-firmware\n\
                 Signed-By: /usr/share/keyrings/debian-archive-keyring.gpg\n\n\
                 Types: deb\n\
                 URIs: http://security.debian.org/debian-security\n\
                 Suites: {codename}-security\n\
                 Components: main contrib non-free non-free-firmware\n\
                 Signed-By: /usr/share/keyrings/debian-archive-keyring.gpg\n"
            );
            privileged_file::write(Path::new(DEB822_SOURCE), content.as_bytes(), "Debian APT deb822 migration")?;
            let notice = b"# Migrated to /etc/apt/sources.list.d/debian.sources by cozydot\n";
            privileged_file::write(Path::new(LEGACY_SOURCE), notice, "Debian APT legacy source truncate")?;
            return Ok(());
        }

        let metadata = fs::symlink_metadata(DEB822_SOURCE).with_context(|| format!("stat {DEB822_SOURCE}"))?;
        ensure!(!metadata.is_symlink(), "Debian APT source path is a symlink: {DEB822_SOURCE}");
        ensure!(metadata.is_file(), "Debian APT source path is not a regular file: {DEB822_SOURCE}");

        let original = fs::read_to_string(DEB822_SOURCE).with_context(|| format!("read {DEB822_SOURCE}"))?;
        let mut replacement = String::with_capacity(original.len());
        for line in original.split_inclusive('\n') {
            let body = line.strip_suffix('\n').unwrap_or(line);
            let Some((name, values)) = body.split_once(':') else {
                replacement.push_str(line);
                continue;
            };
            if !name.eq_ignore_ascii_case("Components") {
                replacement.push_str(line);
                continue;
            }
            let existing: Vec<&str> = values.split_ascii_whitespace().collect();
            if !existing.contains(&"main") {
                replacement.push_str(line);
                continue;
            }
            let missing: Vec<&str> = COMPONENTS.into_iter().filter(|c| !existing.contains(c)).collect();
            if missing.is_empty() {
                replacement.push_str(line);
                continue;
            }
            let active_end = body.trim_end().len();
            let newline = if line.ends_with('\n') { "\n" } else { "" };
            let updated = format!("{} {}{}{}", &body[..active_end], missing.join(" "), &body[active_end..], newline);
            replacement.push_str(&updated);
        }
        if replacement == original {
            return Ok(());
        }
        // catch edits since the 1st read before replacing the file
        ensure!(fs::read_to_string(DEB822_SOURCE)? == original, "Debian APT source changed concurrently before write");
        privileged_file::write(Path::new(DEB822_SOURCE), replacement.as_bytes(), "Debian APT component write")?;
        Ok(())
    }
}
