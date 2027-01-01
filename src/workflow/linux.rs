//! Linux-specific apply stages & APT prerequisite derivation

use anyhow::Result;

use crate::{
    config::{AptArch, Config, Enablement, Gnome, LinuxDesktop, LinuxPrograms, select_distro_uri},
    operations::{
        desktop::gnome,
        host::{self, snapd},
        integrations::docker,
        packages::{appimage, apt, binary, flatpak},
    },
    platform::{Arch, DesktopKind, Distro, Platform, PlatformIdentity},
    spinner::run,
    style::WARNING,
    workflow::homebrew,
};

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

pub(super) fn system(config: &Config, platform: &Platform) -> Result<()> {
    let PlatformIdentity::Linux { distro, .. } = platform.identity else { unreachable!() };
    if distro == Distro::Debian {
        if config.system.linux.debian.as_ref().is_some_and(|debian| debian.sudo_group) {
            run("Configuring", "sudo group membership", || host::ensure_in_group("sudo", "sudo"))?;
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

pub(super) fn packages(config: &Config, platform: &Platform) -> Result<()> {
    let mut repos = Vec::new();
    let mut repo_conflicts = Vec::new();
    let mut repo_packages = Vec::new();
    let apt_arch = match platform.arch {
        Arch::X86_64 => AptArch::Amd64,
        Arch::Aarch64 => AptArch::Arm64,
    };
    // skip repos that do not publish for this host arch / distro family
    for (name, repo) in &config.packages.linux.apt.repos {
        if repo.arch.as_ref().is_some_and(|values| !values.contains(&apt_arch)) {
            let arch = platform.arch.debian();
            let msg = format!("skipping {name} APT repository, not available for {arch}");
            anstream::eprintln!("{WARNING}warning:{WARNING:#} {msg}");
            continue;
        }
        let Some(source_uri) = select_distro_uri(&repo.uris, platform.identity) else {
            let PlatformIdentity::Linux { distro } = platform.identity else { continue };
            let name_distro = match distro {
                Distro::Ubuntu => "ubuntu",
                Distro::Debian => "debian",
            };
            let msg = format!("skipping {name} APT repository, no URI for {name_distro}");
            anstream::eprintln!("{WARNING}warning:{WARNING:#} {msg}");
            continue;
        };
        let suite = if repo.suite == "codename" { platform.distro_codename.clone() } else { repo.suite.clone() };
        let apt_repo = apt::repo::AptRepo::new(name, repo, source_uri.to_owned(), suite, platform.arch);
        repos.push((name.as_str(), apt_repo));
        repo_conflicts.extend(repo.conflicts.iter().cloned());
        repo_packages.extend(repo.packages.iter().cloned());
    }
    let flatpak_apps = &config.packages.linux.flatpak.apps;
    let has_gnome = platform.desktop == DesktopKind::Gnome;
    let prereqs = apt_prereqs(config, !flatpak_apps.is_empty(), has_homebrew(config), has_gnome);

    // install package prerequisites before 3rd-party repositories
    if apt::any_missing(&prereqs)? {
        run("Updating", "APT package metadata", apt::update)?;
        run("Installing", "APT prerequisites", || apt::install(&prereqs))?;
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
    for package in &config.packages.linux.binaries {
        let Some(url) = package.urls.get(&platform.arch) else {
            let name = &package.name;
            let arch = platform.arch.as_str();
            let msg = format!("skipping {name} binary package, no {arch} URL configured");
            anstream::eprintln!("{WARNING}warning:{WARNING:#} {msg}");
            continue;
        };
        if !binary::is_installed(package)? {
            run("Installing", &format!("{} binary package", package.name), || binary::install(package, url))?;
        }
    }
    // Homebrew on Linux installs GUI casks as AppImages in ~/Applications without .desktop files,
    // so start appimaged to register them in the desktop launcher
    let has_casks = !config.packages.homebrew.casks.is_empty() || !config.packages.linux.homebrew.casks.is_empty();
    if platform.desktop != DesktopKind::None && has_casks {
        run("Installing", "appimaged", || appimage::install_daemon(platform.arch))?;
    }
    homebrew::apply(&config.packages.homebrew, &config.packages.linux.homebrew, false)?;
    Ok(())
}

// derive base & conditional APT prerequisites needed by packages / linux_update
pub(super) fn apt_prereqs(config: &Config, flatpak: bool, homebrew: bool, desktop: bool) -> Vec<String> {
    let mut prereqs = APT_PREREQS.into_iter().map(str::to_owned).collect::<Vec<_>>();
    if flatpak {
        prereqs.push("flatpak".into());
    }
    if homebrew {
        prereqs.extend(["file".into(), "procps".into()]);
    }
    if desktop {
        let theme = config.desktop.as_ref().and_then(|desktop| desktop.theme);
        let linux_desktop = config.desktop.as_ref().and_then(|desktop| desktop.linux.as_ref());
        if theme.is_some() || linux_desktop.is_some_and(LinuxDesktop::has_intent) {
            prereqs.extend(["dconf-cli".into(), "libglib2.0-bin".into()]);
            if linux_desktop.and_then(|desktop| desktop.gnome.as_ref()).is_some_and(Gnome::has_intent) {
                prereqs.push("gnome-shell".into());
            }
        }
    }
    prereqs
}

pub(super) fn has_homebrew(config: &Config) -> bool {
    let shared = &config.packages.homebrew;
    let linux = &config.packages.linux.homebrew;
    !shared.formulae.is_empty() || !shared.casks.is_empty() || !linux.formulae.is_empty() || !linux.casks.is_empty()
}

pub(super) fn programs(programs: &LinuxPrograms) -> Result<()> {
    if let Some(docker) = &programs.docker {
        if docker.group {
            host::require_cli("Docker", "docker")?;
            run("Configuring", "Docker group membership", || host::ensure_in_group("Docker", "docker"))?;
        }
        if let Some(logging) = &docker.logging {
            let max_size = logging.max_size.as_deref();
            run("Configuring", "Docker logging driver", || docker::set_logging_driver(&logging.driver, max_size))?;
        }
    }
    if programs.libvirt.as_ref().is_some_and(|libvirt| libvirt.group) {
        host::require_cli("libvirt", "virsh")?;
        run("Configuring", "libvirt group membership", || host::ensure_in_group("libvirt", "libvirt"))?;
    }
    if programs.tailscale.as_ref().is_some_and(|tailscale| tailscale.operator) {
        host::require_cli("Tailscale", "tailscale")?;
        run("Configuring", "Tailscale operator", || {
            let username = host::effective_username()?;
            let operator = format!("--operator={username}");
            host::run("Tailscale operator", "sudo", ["tailscale", "set", &operator])?;
            Ok(())
        })?;
    }
    Ok(())
}

pub(super) fn desktop(config: &Config, platform: &Platform) -> Result<()> {
    let theme = config.desktop.as_ref().and_then(|desktop| desktop.theme);
    let linux = config.desktop.as_ref().and_then(|desktop| desktop.linux.as_ref());
    let has_gnome_intent = theme.is_some() || linux.is_some_and(LinuxDesktop::has_intent);
    if !has_gnome_intent {
        return Ok(());
    }
    if platform.desktop != DesktopKind::Gnome {
        let detected = platform.desktop.as_str();
        let msg = format!("desktop settings require GNOME (detected {detected:?}), skipping desktop");
        anstream::eprintln!("{WARNING}warning:{WARNING:#} {msg}");
        return Ok(());
    }
    if let Some(theme) = theme {
        run("Setting", "desktop color scheme", || gnome::set_color_scheme(theme))?;
    }
    let Some(gnome) = linux.and_then(|desktop| desktop.gnome.as_ref()).filter(|gnome| gnome.has_intent()) else {
        return Ok(());
    };
    let settings = (&gnome.button_layout, &gnome.center_new_windows, &gnome.files, &gnome.idle, &gnome.keyboard);
    if !matches!(settings, (None, None, None, None, None)) {
        run("Writing", "GNOME settings", || gnome::apply_settings(gnome))?;
    }
    if let Some(executable) = &gnome.terminal {
        run("Setting", "default terminal", || gnome::set_terminal(executable))?;
    }
    let mut relogin_required = false;
    if !gnome.extensions.is_empty() {
        let outcome = run("Applying", "GNOME extensions", || gnome::apply_extensions(&gnome.extensions))?;
        relogin_required |= outcome == gnome::Outcome::LoginRequired;
    }
    if gnome.app_indicator {
        let outcome = run("Installing", "AppIndicator Support", gnome::apply_app_indicator)?;
        relogin_required |= outcome == gnome::Outcome::LoginRequired;
    }
    if gnome.dash_to_dock {
        let outcome = run("Installing", "Dash to Dock", gnome::apply_dash_to_dock)?;
        relogin_required |= outcome == gnome::Outcome::LoginRequired;
    }
    if gnome.rounded_window_corners {
        let outcome = run("Installing", "Rounded Window Corners", gnome::apply_rounded_window_corners)?;
        relogin_required |= outcome == gnome::Outcome::LoginRequired;
    }
    if relogin_required {
        eprintln!("note: log out & back in to finish activating GNOME extensions");
    }
    Ok(())
}
