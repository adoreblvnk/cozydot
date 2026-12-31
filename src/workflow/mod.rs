//! Derive prerequisites & run each platform's operations in dependency order

mod dotfiles;
mod linux;
mod macos;
mod update;

pub use dotfiles::{dotfiles, unlink};
pub use update::update;

use anyhow::{Result, bail, ensure};
use clap::ValueEnum;

use crate::{
    config::{Config, Tools},
    operations::{
        desktop::fonts,
        host::{self, git_identity},
        integrations::skills,
        packages::{apt, homebrew, npm},
        toolchains::{bun, go, rustup, uv},
    },
    platform::{Arch, Platform, PlatformIdentity},
    spinner::run,
    stage::Stage,
    style::{ERROR, WARNING},
};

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
    // Bun's Linux installer downloads a zip, so ensure curl & unzip exist when bunx is missing
    if stage == Stage::Skills && !macos && !host::has_executable_on_path("bunx") {
        for command in [StageCommand::Curl, StageCommand::Unzip] {
            if !host::has_executable_on_path(command.executable()) {
                missing.push(command);
            }
        }
    }
    if stage.needs_sudo() || missing.iter().any(|command| command.needs_sudo(macos)) {
        host::validate_sudo("sudo access")?;
    }
    install_stage_commands(config, macos, &missing)?;
    run_stage(config, platform, stage, items)
}

// commands a single-stage run installs when missing from PATH
#[derive(Clone, Copy)]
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
fn install_stage_commands(config: &Config, macos: bool, missing: &[StageCommand]) -> Result<()> {
    let mut apt_packages = Vec::new();
    let mut need_bun = false;
    for &command in missing {
        match command {
            StageCommand::Curl => apt_packages.push("curl".to_owned()),
            StageCommand::FcCache => apt_packages.push("fontconfig".to_owned()),
            StageCommand::Unzip => apt_packages.push("unzip".to_owned()),
            StageCommand::Stow if macos => {
                run("Installing", "stow", || homebrew::install_packages(&["stow".into()], &[]))?;
            }
            StageCommand::Stow => apt_packages.push("stow".to_owned()),
            StageCommand::Bunx => need_bun = true,
        }
    }
    // install APT prerequisites first because Bun's Linux installer needs curl & unzip
    if !apt_packages.is_empty() {
        run("Updating", "APT package metadata", apt::update)?;
        run("Installing", &apt_packages.join(", "), || apt::install(&apt_packages))?;
    }
    if need_bun {
        let selector = config.tools.bun.as_deref().unwrap_or("latest");
        if !bun::is_version_installed(selector)? {
            run("Installing", "Bun", || bun::install(selector))?;
        }
    }
    Ok(())
}

fn run_stage(config: &Config, platform: &Platform, stage: Stage, items: &[String]) -> Result<()> {
    let macos = platform.identity == PlatformIdentity::Macos;
    match stage {
        Stage::System if macos => macos::system(config),
        Stage::System => linux::system(config, platform),
        Stage::Packages if macos => macos::packages(config),
        Stage::Packages => linux::packages(config, platform),
        Stage::Tools => apply_tools(&config.tools, platform.arch),
        Stage::Fonts => apply_fonts(&config.fonts.nerd),
        Stage::Dotfiles => dotfiles(config, platform, items),
        Stage::Programs if macos => Ok(()),
        Stage::Programs => linux::programs(&config.programs.linux),
        Stage::Desktop if macos => macos::desktop(config),
        Stage::Desktop => linux::desktop(config),
        Stage::Skills => apply_skills(&selected_skills(&config.skills, items)?),
    }
}

fn apply_tools(tools: &Tools, arch: Arch) -> Result<()> {
    if let Some(selector) = tools.rust.as_deref()
        && !rustup::is_installed()?
    {
        run("Installing", "Rust toolchain", || rustup::install(selector))?;
    }
    if let Some(selector) = tools.bun.as_deref()
        && !bun::is_version_installed(selector)?
    {
        run("Installing", "Bun", || bun::install(selector))?;
    }
    if let Some(selector) = &tools.python {
        if !uv::is_installed()? {
            run("Installing", "uv", uv::install)?;
        }
        if !uv::is_python_installed(selector)? {
            run("Installing", "Python", || uv::install_python(selector))?;
        }
    }
    if let Some(selector) = tools.go.as_deref()
        && !go::is_installed(selector, arch)?
    {
        run("Installing", "Go toolchain", || go::install(selector, arch))?;
    }
    if npm::any_missing(&tools.npm)? {
        run("Installing", "npm packages", || npm::install(&tools.npm))?;
    }
    Ok(())
}

fn apply_fonts(families: &[String]) -> Result<()> {
    if fonts::any_missing(families)? {
        run("Installing", "Nerd Fonts", || fonts::apply(families, false))?;
    }
    Ok(())
}

fn apply_skills(skills: &[String]) -> Result<()> {
    if !skills.is_empty() {
        run("Installing", "agent skills", || skills::install(skills))?;
    }
    Ok(())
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
