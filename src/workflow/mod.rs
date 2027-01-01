//! Derive prerequisites & run each platform's operations in dependency order

mod dotfiles;
mod homebrew;
mod linux;
mod macos;
mod update;

pub use dotfiles::{dotfiles, override_package, unlink};
pub use update::{self_update, update};

use anyhow::{Result, bail, ensure};
use clap::ValueEnum;

use crate::{
    config::{Config, Tools},
    operations::{
        desktop::fonts,
        host::{self, git_identity},
        integrations::skills,
        packages::{self, apt},
        toolchains::{bun, go, rustup, uv},
    },
    platform::{Arch, Platform, PlatformIdentity},
    spinner::run,
    style::{ERROR, WARNING},
};

/// Stages in run order, each mapping to 1 top-level config key
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Stage {
    System,
    Packages,
    Tools,
    Fonts,
    Dotfiles,
    Programs,
    Desktop,
    Skills,
}

impl Stage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Packages => "packages",
            Self::Tools => "tools",
            Self::Fonts => "fonts",
            Self::Dotfiles => "dotfiles",
            Self::Programs => "programs",
            Self::Desktop => "desktop",
            Self::Skills => "skills",
        }
    }

    /// Stage that must succeed first
    pub fn depends_on(self) -> Option<Self> {
        match self {
            Self::System => None,
            Self::Packages => Some(Self::System),
            Self::Tools => Some(Self::Packages),
            Self::Fonts => Some(Self::Packages),
            Self::Dotfiles => Some(Self::Packages),
            Self::Programs => Some(Self::Packages),
            Self::Desktop => Some(Self::Packages),
            Self::Skills => Some(Self::Tools),
        }
    }

    /// Whether the stage writes as root, eg apt, `/usr/local/go` & Docker config
    pub fn needs_sudo(self) -> bool {
        matches!(self, Self::System | Self::Packages | Self::Tools | Self::Programs)
    }
}

/// Run every stage / only `stage` with `items`
/// A failed stage skips the stages that depend on it
pub fn apply(config: &Config, platform: &Platform, stage: Option<Stage>, items: &[String]) -> Result<()> {
    crate::paths::home()?;
    let Some(stage) = stage else {
        // a full run includes system & packages, which need sudo
        host::validate_sudo("sudo access")?;
        let mut failed: Vec<Stage> = Vec::new();
        let mut skipped: Vec<Stage> = Vec::new();
        for &stage in Stage::value_variants() {
            if let Some(dep) = stage.depends_on()
                && (failed.contains(&dep) || skipped.contains(&dep))
            {
                anstream::eprintln!("{WARNING}skipped:{WARNING:#} {} needs {}", stage.as_str(), dep.as_str());
                skipped.push(stage);
                continue;
            }
            if let Err(error) = run_stage(config, platform, stage, &[]) {
                anstream::eprintln!("{ERROR}error:{ERROR:#} {} stage failed: {error:#}", stage.as_str());
                failed.push(stage);
            }
        }
        git_identity::check()?;
        let names = |stages: &[Stage]| stages.iter().map(|stage| stage.as_str()).collect::<Vec<_>>().join(", ");
        let skipped = if skipped.is_empty() { "none".to_owned() } else { names(&skipped) };
        ensure!(failed.is_empty(), "failed: {}, skipped: {skipped}", names(&failed));
        return Ok(());
    };
    let allows_items = items.is_empty() || matches!(stage, Stage::Dotfiles | Stage::Skills);
    ensure!(allows_items, "`{}` takes no items, only `dotfiles` & `skills` do", stage.as_str());
    // validate items before installing prerequisites for the stage
    match stage {
        Stage::Dotfiles => _ = dotfiles::selected_packages(config, platform, items)?,
        Stage::Skills => _ = selected_skills(&config.skills, items)?,
        _ => {}
    }
    let macos = platform.identity == PlatformIdentity::Macos;
    let mut missing = Vec::new();
    for &command in StageCommand::for_stage(stage, macos) {
        if !host::has_executable_on_path(command.executable()) {
            missing.push(command);
        }
    }
    if stage == Stage::Skills && !macos && missing.contains(&StageCommand::Bunx) {
        for command in [StageCommand::Curl, StageCommand::Unzip] {
            if !host::has_executable_on_path(command.executable()) {
                missing.push(command);
            }
        }
    }
    if stage.needs_sudo() || missing.iter().any(|command| command.needs_sudo(macos)) {
        host::validate_sudo("sudo access")?;
    }
    install_stage_commands(macos, &missing)?;
    run_stage(config, platform, stage, items)
}

// filter configured skills when the user passes item names to `cozydot apply skills`
// an item matches a whole `owner/repo@skill` entry / the skill name after `@`
fn selected_skills(skills: &[String], items: &[String]) -> Result<Vec<String>> {
    if items.is_empty() {
        return Ok(skills.to_vec());
    }
    let mut selected = Vec::new();
    for item in items {
        let found = skills.iter().find(|s| *s == item || s.rsplit_once('@').is_some_and(|(_, name)| name == item));
        let Some(entry) = found else {
            bail!("skill {item:?} is not configured, see `cozydot config get skills`");
        };
        selected.push(entry.clone());
    }
    Ok(selected)
}

// commands a single-stage run installs when missing from PATH
#[derive(Clone, Copy, PartialEq, Eq)]
enum StageCommand {
    Curl,
    FcCache,
    Stow,
    Unzip,
    Bunx,
}

impl StageCommand {
    fn for_stage(stage: Stage, macos: bool) -> &'static [Self] {
        match stage {
            Stage::Fonts if macos => &[Self::Curl],
            Stage::Fonts => &[Self::Curl, Self::FcCache],
            Stage::Dotfiles => &[Self::Stow],
            Stage::Skills => &[Self::Bunx],
            _ => &[],
        }
    }

    fn executable(self) -> &'static str {
        match self {
            Self::Curl => "curl",
            Self::FcCache => "fc-cache",
            Self::Stow => "stow",
            Self::Unzip => "unzip",
            Self::Bunx => "bunx",
        }
    }

    fn needs_sudo(self, macos: bool) -> bool {
        // only Linux APT installs need sudo, since bun installs into $HOME & macOS uses Homebrew
        !macos && !matches!(self, Self::Bunx)
    }
}

// install only the missing commands 1 stage needs instead of running the whole packages stage
fn install_stage_commands(macos: bool, missing: &[StageCommand]) -> Result<()> {
    let mut apt_packages = Vec::new();
    for &command in missing {
        match command {
            StageCommand::Curl => apt_packages.push("curl".to_owned()),
            StageCommand::FcCache => apt_packages.push("fontconfig".to_owned()),
            StageCommand::Unzip => apt_packages.push("unzip".to_owned()),
            StageCommand::Stow if macos => {
                run("Installing", "stow", || packages::homebrew::install_packages(&["stow".into()], &[]))?;
            }
            StageCommand::Stow => apt_packages.push("stow".to_owned()),
            StageCommand::Bunx => {}
        }
    }
    // install APT prerequisites first because Bun's Linux installer needs curl & unzip
    if !apt_packages.is_empty() {
        run("Updating", "APT package metadata", apt::update)?;
        run("Installing", &apt_packages.join(", "), || apt::install(&apt_packages))?;
    }
    if missing.contains(&StageCommand::Bunx) && bun::find_executable()?.is_none() {
        run("Installing", "Bun", bun::install)?;
    }
    Ok(())
}

fn run_stage(config: &Config, platform: &Platform, stage: Stage, items: &[String]) -> Result<()> {
    let macos = platform.identity == PlatformIdentity::Macos;
    match stage {
        Stage::System if macos => macos::system(config),
        Stage::System => linux::system(config, platform),
        Stage::Packages if macos => homebrew::apply(&config.packages.homebrew, &config.packages.macos.homebrew, true),
        Stage::Packages => linux::packages(config, platform),
        Stage::Tools => apply_tools(&config.tools, platform.arch),
        Stage::Fonts => {
            if fonts::any_missing(&config.fonts.nerd)? {
                run("Installing", "Nerd Fonts", || fonts::apply(&config.fonts.nerd, false))?;
            }
            Ok(())
        }
        Stage::Dotfiles => dotfiles(config, platform, items),
        Stage::Programs if macos => Ok(()),
        Stage::Programs => linux::programs(&config.programs.linux),
        Stage::Desktop if macos => macos::desktop(config),
        Stage::Desktop => linux::desktop(config, platform),
        Stage::Skills => {
            let selected = selected_skills(&config.skills, items)?;
            if !selected.is_empty() {
                run("Installing", "agent skills", || skills::install(&selected))?;
            }
            Ok(())
        }
    }
}

fn apply_tools(tools: &Tools, arch: Arch) -> Result<()> {
    if let Some(selector) = tools.rust.as_ref().and_then(|tool| tool.version.as_deref())
        && !rustup::is_installed()?
    {
        run("Installing", "Rust toolchain", || rustup::install(selector))?;
    }
    if let Some(bun_cfg) = &tools.bun
        && bun_cfg.enabled
        && bun::find_executable()?.is_none()
    {
        run("Installing", "Bun", bun::install)?;
    }
    if let Some(selector) = tools.python.as_ref().and_then(|tool| tool.version.as_deref()) {
        if !uv::is_installed()? {
            run("Installing", "uv", uv::install)?;
        }
        if !uv::is_python_installed(selector)? {
            run("Installing", "Python", || uv::install_python(selector))?;
        }
    }
    if let Some(selector) = tools.go.as_ref().and_then(|tool| tool.version.as_deref())
        && !go::is_installed(selector, arch)?
    {
        run("Installing", "Go toolchain", || go::install(selector, arch))?;
    }
    if let Some(bun_cfg) = &tools.bun
        && !bun_cfg.packages.is_empty()
    {
        let missing = bun::missing_packages(&bun_cfg.packages)?;
        if !missing.is_empty() {
            run("Installing", "Bun packages", || bun::install_packages(&missing))?;
        }
    }
    Ok(())
}
