//! Derive prerequisites & run each platform's operations in dependency order

use crate::{
    config::{
        AptArch, BinaryFormat, Config, Enablement, Gnome, LinuxDesktop, LinuxPrograms, MacosDesktop, Tools,
        select_distro_uri, select_repo_codename,
    },
    operations::{
        desktop::{fonts, gnome, macos as macos_defaults},
        dotfiles,
        host::{self, git_identity, sudo, users},
        integrations::{docker, skills},
        packages::{apt, binary, flatpak, homebrew, npm, snapd},
        self_update,
        toolchains::{fnm, go, rustup, uv},
    },
    platform::{Arch, Distro, Platform, PlatformIdentity},
    spinner::run,
    stage::Stage,
    style::{ERROR, WARNING},
};
use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use std::{os::unix::process::CommandExt, path::PathBuf, process::Command};

// set by `update` when it re-runs itself after installing a new binary
const SELF_UPDATED: &str = "COZYDOT_SELF_UPDATED";

const APT_PREREQS: [&str; 10] = [
    "build-essential",
    "ca-certificates",
    "curl",
    "fontconfig",
    "git",
    "gnupg",
    "stow",
    "unzip",
    "xdg-terminal-exec",
    "xz-utils",
];

/// Run every stage / only `stage` with `items`
/// A failed stage skips the stages that depend on it
pub fn apply(config: &Config, platform: &Platform, stage: Option<Stage>, items: &[String]) -> Result<()> {
    host::home()?;
    let Some(stage) = stage else {
        // a full run includes system & packages, which need sudo
        sudo::validate_access("sudo access")?;
        let mut failed: Vec<Stage> = Vec::new();
        let mut skipped: Vec<Stage> = Vec::new();
        for &stage in Stage::value_variants() {
            let blocked =
                stage.depends_on().filter(|dependency| failed.contains(dependency) || skipped.contains(dependency));
            if let Some(dependency) = blocked {
                anstream::eprintln!("{WARNING}skipped:{WARNING:#} {} needs {}", stage.name(), dependency.name());
                skipped.push(stage);
                continue;
            }
            if let Err(error) = run_stage(config, platform, stage, &[]) {
                anstream::eprintln!("{ERROR}error:{ERROR:#} {} stage failed: {error:#}", stage.name());
                failed.push(stage);
            }
        }
        git_identity::check()?;
        let names = |stages: &[Stage]| stages.iter().map(|stage| stage.name()).collect::<Vec<_>>().join(", ");
        let skipped = if skipped.is_empty() { "none".to_owned() } else { names(&skipped) };
        ensure!(failed.is_empty(), "failed: {}, skipped: {skipped}", names(&failed));
        return Ok(());
    };
    ensure!(
        items.is_empty() || matches!(stage, Stage::Dotfiles | Stage::Skills),
        "`{}` takes no items, only `dotfiles` & `skills` do",
        stage.name()
    );
    // check items before installing anything for them
    match stage {
        Stage::Dotfiles => _ = selected_packages(config, platform, items)?,
        Stage::Skills => _ = selected_skills(&config.skills, items)?,
        _ => {}
    }
    let missing: Vec<&str> =
        stage.commands().iter().copied().filter(|command| !host::has_executable_on_path(command)).collect();
    // npx installs into $HOME via fnm, other commands via apt
    let apt_needed = platform.identity != PlatformIdentity::Macos && missing.iter().any(|command| *command != "npx");
    if stage.needs_sudo() || apt_needed {
        sudo::validate_access("sudo access")?;
    }
    install_commands(config, platform, &missing)?;
    run_stage(config, platform, stage, items)
}

fn run_stage(config: &Config, platform: &Platform, stage: Stage, items: &[String]) -> Result<()> {
    let macos = platform.identity == PlatformIdentity::Macos;
    match stage {
        Stage::System if macos => macos_system(config),
        Stage::System => linux_system(config, platform),
        Stage::Packages if macos => macos_packages(config),
        Stage::Packages => linux_packages(config, platform),
        Stage::Tools => apply_tools(&config.tools, platform.arch),
        Stage::Fonts => apply_fonts(&config.fonts.nerd),
        Stage::Dotfiles => dotfiles(config, platform, items),
        Stage::Skills => apply_skills(&selected_skills(&config.skills, items)?),
        Stage::Programs if macos => Ok(()),
        Stage::Programs => linux_programs(&config.programs.linux),
        Stage::Desktop if macos => macos_desktop(config),
        Stage::Desktop => linux_desktop(config),
    }
}

// install only what 1 stage needs, never the whole packages stage
fn install_commands(config: &Config, platform: &Platform, missing: &[&str]) -> Result<()> {
    let macos = platform.identity == PlatformIdentity::Macos;
    let mut apt_packages = Vec::new();
    for &command in missing {
        match command {
            "npx" => {
                if !fnm::is_installed()? {
                    run("Installing", "fnm", fnm::install)?;
                }
                let selector = config.tools.node.as_deref().unwrap_or("lts");
                if !fnm::is_version_installed(selector)? {
                    run("Installing", "Node.js", || fnm::install_version(selector))?;
                }
            }
            "stow" if macos => run("Installing", "stow", || homebrew::install_packages(&["stow".into()], &[]))?,
            "fc-cache" => apt_packages.push("fontconfig".to_owned()),
            command => apt_packages.push(command.to_owned()),
        }
    }
    if !apt_packages.is_empty() {
        run("Updating", "APT package metadata", apt::update)?;
        run("Installing", &apt_packages.join(", "), || apt::install(&apt_packages))?;
    }
    Ok(())
}

// an item matches a whole `owner/repo@skill` entry or the skill name after `@`
fn selected_skills(skills: &[String], items: &[String]) -> Result<Vec<String>> {
    if items.is_empty() {
        return Ok(skills.to_vec());
    }
    let mut selected = Vec::new();
    for item in items {
        let entry =
            skills.iter().find(|entry| *entry == item || entry.rsplit_once('@').is_some_and(|(_, name)| name == item));
        let entry =
            entry.with_context(|| format!("skill {item:?} is not configured, see `cozydot config get skills`"))?;
        selected.push(entry.clone());
    }
    Ok(selected)
}

/// Link configured dotfile packages / only `items`
pub fn dotfiles(config: &Config, platform: &Platform, items: &[String]) -> Result<()> {
    let replace = config.dotfiles.replace;
    for (dir, packages) in dotfile_sources(&selected_packages(config, platform, items)?)? {
        run("Applying", "dotfiles", || dotfiles::apply(&dir, &packages, replace))?;
    }
    Ok(())
}

/// Copy configured dotfile packages / only `items` into $HOME & stop managing them
pub fn unlink(config: &Config, platform: &Platform, items: &[String]) -> Result<()> {
    for (dir, packages) in dotfile_sources(&selected_packages(config, platform, items)?)? {
        run("Unlinking", "dotfiles", || dotfiles::unlink(&dir, &packages))?;
    }
    let backups = crate::paths::state_home()?.join("cozydot/dotfile-backups");
    if backups.is_dir() {
        eprintln!("note: files cozydot replaced earlier are in {}", crate::paths::tilde(&backups)?.display());
    }
    Ok(())
}

fn selected_packages(config: &Config, platform: &Platform, items: &[String]) -> Result<Vec<String>> {
    let packages = config.dotfiles.packages(platform);
    if items.is_empty() {
        return Ok(packages);
    }
    for item in items {
        ensure!(packages.contains(item), "dotfiles package {item:?} is not configured for this platform");
    }
    Ok(items.to_vec())
}

// a user package in ~/.config/cozydot/dotfiles wins over a built-in one
fn dotfile_sources(packages: &[String]) -> Result<Vec<(PathBuf, Vec<String>)>> {
    if packages.is_empty() {
        return Ok(Vec::new());
    }
    host::home()?;
    let user_dir = crate::paths::config_dir()?.join("dotfiles");
    let (user, builtin): (Vec<String>, Vec<String>) =
        packages.iter().cloned().partition(|package| user_dir.join(package).is_dir());
    let mut sources = Vec::new();
    if !user.is_empty() {
        sources.push((user_dir, user));
    }
    if !builtin.is_empty() {
        sources.push((crate::bundle::unpack_dotfiles()?, builtin));
    }
    Ok(sources)
}

/// Update cozydot, then configured software, then built-in dotfiles
pub fn update(config: &Config, platform: &Platform) -> Result<()> {
    host::home()?;
    // rerun with the new binary so its built-in dotfiles apply
    if std::env::var_os(SELF_UPDATED).is_none() && self_update()? {
        let error =
            Command::new(std::env::current_exe()?).args(std::env::args_os().skip(1)).env(SELF_UPDATED, "1").exec();
        return Err(error).context("run updated cozydot");
    }
    match platform.identity {
        PlatformIdentity::Macos => macos_update(config)?,
        PlatformIdentity::Linux { .. } => linux_update(config)?,
    }
    if config.tools.update {
        update_tools(&config.tools, platform.arch)?;
    }
    if config.fonts.update && !config.fonts.nerd.is_empty() {
        run("Updating", "Nerd Fonts", || fonts::apply(&config.fonts.nerd, true))?;
    }
    dotfiles(config, platform, &[])
}

fn linux_system(config: &Config, platform: &Platform) -> Result<()> {
    let PlatformIdentity::Linux { distro, .. } = platform.identity else { unreachable!() };
    if distro == Distro::Debian {
        if config.system.linux.debian.as_ref().is_some_and(|debian| debian.sudo_group) {
            run("Configuring", "sudo group membership", users::ensure_in_sudo_group)?;
        }
        run("Enabling", "Debian APT components", || apt::repo::debian_components::add(&platform.distro_codename))?;
    }
    if let (Distro::Ubuntu, Some(ubuntu)) = (distro, &config.system.linux.ubuntu) {
        if let Some(state) = ubuntu.unattended_upgrades {
            run("Configuring", "unattended-upgrades", || apt::set_unattended_upgrades(state == Enablement::Enabled))?;
        }
        if let Some(state) = ubuntu.snapd {
            run("Configuring", "snapd", || snapd::set_enabled(state == Enablement::Enabled))?;
        }
        if ubuntu.restricted_extras && apt::any_missing(&["ubuntu-restricted-extras".into()])? {
            run("Installing", "ubuntu-restricted-extras", || apt::install(&["ubuntu-restricted-extras".into()]))?;
        }
    }
    Ok(())
}

fn linux_packages(config: &Config, platform: &Platform) -> Result<()> {
    let theme = config.desktop.as_ref().and_then(|desktop| desktop.theme);
    let desktop_config = config.desktop.as_ref().and_then(|desktop| desktop.linux.as_ref());
    let mut apt_prereqs = APT_PREREQS.into_iter().map(str::to_owned).collect::<Vec<_>>();
    let mut repos = Vec::new();
    let mut repo_conflicts = Vec::new();
    let mut repo_packages = Vec::new();
    let apt_arch = match platform.arch {
        Arch::X86_64 => AptArch::Amd64,
        Arch::Aarch64 => AptArch::Arm64,
    };
    // skip repos that do not publish for this host arch / distro family
    for repo in &config.packages.linux.apt.repos {
        if repo.arch.as_ref().is_some_and(|values| !values.contains(&apt_arch)) {
            continue;
        }
        let Some((key, source_uri)) = select_distro_uri(&repo.uris, platform.identity) else { continue };
        let suite =
            if repo.suite == "codename" { select_repo_codename(key, platform).to_owned() } else { repo.suite.clone() };
        let apt_repo = apt::repo::AptRepo::new(repo, source_uri.to_owned(), suite, platform.arch);
        repos.push((repo.name.as_str(), apt_repo));
        repo_conflicts.extend(repo.conflicts.iter().cloned());
        repo_packages.extend(repo.packages.iter().cloned());
    }
    let flatpak_apps = &config.packages.linux.flatpak.apps;
    if !flatpak_apps.is_empty() {
        apt_prereqs.push("flatpak".into());
    }
    if has_linux_homebrew(config) {
        apt_prereqs.extend(["file".into(), "procps".into()]);
    }
    let mut deb_binaries = Vec::new();
    let mut executables = Vec::new();
    for package in &config.packages.linux.binaries {
        let Some(url) = package.urls.get(&platform.arch) else { continue };
        match package.format {
            BinaryFormat::Deb => deb_binaries.push((package, url.as_str())),
            BinaryFormat::Executable => executables.push((package, url.as_str())),
        }
    }
    if theme.is_some() || desktop_config.is_some_and(LinuxDesktop::has_intent) {
        apt_prereqs.extend(["dconf-cli".into(), "libglib2.0-bin".into()]);
        if desktop_config.and_then(|desktop| desktop.gnome.as_ref()).is_some_and(Gnome::has_intent) {
            apt_prereqs.push("gnome-shell".into());
        }
    }

    // install package prerequisites before third-party repositories
    if apt::any_missing(&apt_prereqs)? {
        run("Updating", "APT package metadata", apt::update)?;
        run("Installing", "APT prerequisites", || apt::install(&apt_prereqs))?;
    }
    let apt_install = &config.packages.linux.apt.install;
    if apt::any_missing(apt_install)? {
        run("Installing", "configured APT packages", || apt::install(apt_install))?;
    }
    // add repositories before changing packages supplied by them
    if !repos.is_empty() {
        for (name, apt_repo) in repos {
            run("Adding", &format!("{name} APT repository"), || apt::repo::add(&apt_repo))?;
        }
        run("Updating", "APT package metadata", apt::update)?;
    }
    if apt::any_installed(&repo_conflicts)? {
        run("Removing", "conflicting APT packages", || apt::purge(&repo_conflicts))?;
    }
    if apt::any_missing(&repo_packages)? {
        run("Installing", "APT repository packages", || apt::install(&repo_packages))?;
    }
    if !flatpak_apps.is_empty() {
        run("Adding", "Flathub remote", flatpak::add_flathub_remote)?;
        run("Installing", "Flatpak apps", || flatpak::install(flatpak_apps))?;
    }
    let install_binary = |package, url| -> Result<()> {
        if !binary::is_installed(package)? {
            let subject = format!("{} binary package", package.name);
            run("Installing", &subject, || binary::install(package, url))?;
        }
        Ok(())
    };
    for (package, url) in deb_binaries {
        install_binary(package, url)?;
    }
    for (package, url) in executables {
        install_binary(package, url)?;
    }
    let mut formulae = config.packages.homebrew.formulae.clone();
    formulae.extend_from_slice(&config.packages.linux.homebrew.formulae);
    let mut casks = config.packages.homebrew.casks.clone();
    casks.extend_from_slice(&config.packages.linux.homebrew.casks);
    // start appimaged so it integrates Homebrew GUI casks in ~/Applications
    if !casks.is_empty() {
        run("Installing", "appimaged", || binary::appimage::install_daemon(platform.arch))?;
    }
    if !formulae.is_empty() || !casks.is_empty() {
        if !homebrew::is_installed()? {
            run("Installing", "Homebrew", homebrew::install)?;
        }
        if homebrew::any_missing(&formulae, &casks)? {
            run("Installing", "Homebrew packages", || homebrew::install_packages(&formulae, &casks))?;
        }
    }
    Ok(())
}

fn macos_system(config: &Config) -> Result<()> {
    if config.system.macos.xcode.command_line_tools {
        ensure!(
            host::output("xcode-select", ["-p"]).is_ok_and(|output| output.status.success()),
            "Command Line Tools for Xcode are not installed, run `xcode-select --install` & re-run `cozydot apply`"
        );
    }
    Ok(())
}

fn macos_packages(config: &Config) -> Result<()> {
    let macos_homebrew = &config.packages.macos.homebrew;
    let mut formulae = config.packages.homebrew.formulae.clone();
    formulae.extend_from_slice(&macos_homebrew.formulae);
    let mut casks = config.packages.homebrew.casks.clone();
    casks.extend_from_slice(&macos_homebrew.casks);
    // dotfiles require Stow even when it is absent from configured formulae
    if !formulae.iter().any(|formula| formula == "stow") {
        formulae.push("stow".into());
    }
    // install Homebrew & Stow before applying package-backed user configuration
    if !homebrew::is_installed()? {
        run("Installing", "Homebrew", homebrew::install)?;
    }
    if homebrew::any_missing(&formulae, &casks)? {
        run("Installing", "Homebrew packages", || homebrew::install_packages(&formulae, &casks))?;
    }
    Ok(())
}

fn macos_desktop(config: &Config) -> Result<()> {
    let theme = config.desktop.as_ref().and_then(|desktop| desktop.theme);
    let desktop_config = config.desktop.as_ref().and_then(|desktop| desktop.macos.as_ref());
    if theme.is_some() || desktop_config.is_some_and(MacosDesktop::has_intent) {
        run("Writing", "macOS defaults", || macos_defaults::write_defaults(theme, desktop_config))?;
    }
    Ok(())
}

fn apply_fonts(families: &[String]) -> Result<()> {
    if fonts::any_missing(families)? {
        run("Installing", "Nerd Fonts", || fonts::apply(families, false))?;
    }
    Ok(())
}

fn apply_tools(tools: &Tools, arch: Arch) -> Result<()> {
    if let Some(selector) = tools.rust.as_deref()
        && !rustup::is_installed()?
    {
        run("Installing", "Rust toolchain", || rustup::install(selector))?;
    }
    if let Some(selector) = tools.node.as_deref() {
        if !fnm::is_installed()? {
            run("Installing", "fnm", fnm::install)?;
        }
        if !fnm::is_version_installed(selector)? {
            run("Installing", "Node.js", || fnm::install_version(selector))?;
        }
    }
    if let Some(selector) = &tools.python {
        if !uv::is_installed()? {
            run("Installing", "uv", uv::install)?;
        }
        if !uv::is_python_installed(selector)? {
            run("Installing", "Python", || uv::install_py(selector))?;
        }
    }
    if let Some(selector) = tools.go.as_deref()
        && !go::is_installed(selector, arch)?
    {
        run("Installing", "Go toolchain", || go::install_toolchain(selector, arch))?;
    }
    if npm::any_missing(&tools.npm)? {
        run("Installing", "npm packages", || npm::install(&tools.npm))?;
    }
    Ok(())
}

fn linux_update(config: &Config) -> Result<()> {
    let flatpak = config.packages.linux.flatpak.update;
    let mut apt_prereqs = APT_PREREQS.into_iter().map(str::to_owned).collect::<Vec<_>>();
    if flatpak {
        apt_prereqs.push("flatpak".into());
    }
    let homebrew_update = config.packages.homebrew.update;
    if homebrew_update && has_linux_homebrew(config) {
        apt_prereqs.extend(["file".into(), "procps".into()]);
    }
    let apt_upgrade = config.packages.linux.apt.update;
    let missing_prereqs = apt::any_missing(&apt_prereqs)?;
    let needs_apt = apt_upgrade.is_some() || missing_prereqs;
    let needs_go = config.tools.update && config.tools.go.is_some();
    if needs_apt || needs_go {
        sudo::validate_access("Linux sudo access")?;
    }
    if needs_apt {
        // refresh package metadata before upgrades & prerequisite reconciliation
        run("Updating", "APT package metadata", apt::update)?;
    }
    if let Some(policy) = apt_upgrade {
        run("Upgrading", "APT packages", || apt::upgrade(policy))?;
    }
    if missing_prereqs {
        run("Installing", "APT prerequisites", || apt::install(&apt_prereqs))?;
    }
    if flatpak {
        run("Updating", "Flatpak apps", flatpak::update)?;
    }
    if homebrew_update {
        if !homebrew::is_installed()? {
            run("Installing", "Homebrew", homebrew::install)?;
        }
        run("Updating", "Homebrew packages", || homebrew::update_and_upgrade(true, true))?;
    }
    Ok(())
}

fn macos_update(config: &Config) -> Result<()> {
    let needs_go = config.tools.update && config.tools.go.is_some();
    if config.packages.homebrew.update || needs_go {
        sudo::validate_access("macOS sudo access")?;
    }
    if config.packages.homebrew.update {
        if !homebrew::is_installed()? {
            run("Installing", "Homebrew", homebrew::install)?;
        }
        run("Updating", "Homebrew packages", || homebrew::update_and_upgrade(true, true))?;
    }
    Ok(())
}

// update configured tools, installing missing installers first
fn update_tools(tools: &Tools, arch: Arch) -> Result<()> {
    if let Some(selector) = tools.rust.as_deref() {
        if !rustup::is_installed()? {
            run("Installing", "Rust toolchain", || rustup::install(selector))?;
        } else {
            run("Updating", "Rust toolchains", rustup::update_toolchains)?;
        }
    }
    if let Some(selector) = tools.node.as_deref() {
        if !fnm::is_installed()? {
            run("Installing", "fnm", fnm::install)?;
            run("Installing", "Node.js", || fnm::install_version(selector))?;
        } else {
            run("Updating", "Node.js", || fnm::install_version(selector))?;
        }
    }
    if tools.python.is_some() {
        if !uv::is_installed()? {
            run("Installing", "uv", uv::install)?;
        }
        run("Upgrading", "Python", uv::upgrade_py)?;
    }
    if let Some(selector) = tools.go.as_deref()
        && !go::is_installed(selector, arch)?
    {
        run("Updating", "Go toolchain", || go::update_toolchain(selector, arch))?;
    }
    if !tools.npm.is_empty() && fnm::is_installed()? {
        run("Updating", "npm packages", npm::update)?;
    }
    Ok(())
}

fn has_linux_homebrew(config: &Config) -> bool {
    let shared = &config.packages.homebrew;
    let linux = &config.packages.linux.homebrew;
    !shared.formulae.is_empty() || !shared.casks.is_empty() || !linux.formulae.is_empty() || !linux.casks.is_empty()
}

fn linux_programs(programs: &LinuxPrograms) -> Result<()> {
    if let Some(docker) = &programs.docker {
        if docker.group {
            run("Configuring", "Docker group membership", || users::ensure_in_group("Docker", "docker", "docker"))?;
        }
        if let Some(logging) = &docker.logging {
            run("Configuring", "Docker local logging driver", || {
                docker::set_local_logging_driver(logging.max_size.as_deref())
            })?;
        }
    }
    if programs.libvirt.as_ref().is_some_and(|libvirt| libvirt.group) {
        run("Configuring", "libvirt group membership", || users::ensure_in_group("libvirt", "virsh", "libvirt"))?;
    }
    Ok(())
}

fn apply_skills(skills: &[String]) -> Result<()> {
    if !skills.is_empty() {
        run("Installing", "agent skills", || skills::install(skills))?;
    }
    Ok(())
}

fn linux_desktop(config: &Config) -> Result<()> {
    let theme = config.desktop.as_ref().and_then(|desktop| desktop.theme);
    let desktop = config.desktop.as_ref().and_then(|desktop| desktop.linux.as_ref());
    if let Some(theme) = theme {
        run("Setting", "desktop color scheme", || gnome::set_color_scheme(theme))?;
    }
    let Some(gnome) = desktop.and_then(|desktop| desktop.gnome.as_ref()).filter(|gnome| gnome.has_intent()) else {
        return Ok(());
    };
    if gnome.button_layout.is_some()
        || gnome.center_new_windows.is_some()
        || gnome.files.is_some()
        || gnome.idle.is_some()
        || gnome.keyboard.is_some()
    {
        run("Writing", "GNOME settings", || gnome::apply_settings(gnome))?;
    }
    if let Some(executable) = &gnome.terminal {
        run("Setting", "default terminal", || gnome::set_terminal(executable))?;
    }
    let mut relogin_required = false;
    if !gnome.extensions.is_empty() {
        relogin_required |= run("Applying", "GNOME extensions", || gnome::apply_extensions(&gnome.extensions))?
            == gnome::Outcome::LoginRequired;
    }
    if gnome.dash_to_dock {
        relogin_required |=
            run("Installing", "Dash to Dock", gnome::apply_dash_to_dock)? == gnome::Outcome::LoginRequired;
    }
    if gnome.rounded_window_corners {
        relogin_required |= run("Installing", "Rounded Window Corners", gnome::apply_rounded_window_corners)?
            == gnome::Outcome::LoginRequired;
    }
    if relogin_required {
        eprintln!("note: log out & back in to finish activating GNOME extensions");
    }
    Ok(())
}
