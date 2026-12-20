//! Derive prerequisites & run each platform's operations in dependency order

mod dotfiles;
mod linux;
mod macos;
mod update;

pub use dotfiles::{dotfiles, unlink};
pub use update::update;

use crate::{
    config::{Config, Tools},
    operations::{
        desktop::fonts,
        host::{self, git_identity},
        integrations::skills,
        packages::{apt, homebrew, npm},
        toolchains::{fnm, go, rustup, uv},
    },
    platform::{Arch, Platform, PlatformIdentity},
    spinner::run,
    stage::Stage,
    style::{ERROR, WARNING},
};
use anyhow::{Result, bail, ensure};
use clap::ValueEnum;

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
            if let Some(dependency) = stage.depends_on() {
                let blocked = failed.contains(&dependency) || skipped.contains(&dependency);
                if blocked {
                    anstream::eprintln!("{WARNING}skipped:{WARNING:#} {} needs {}", stage.name(), dependency.name());
                    skipped.push(stage);
                    continue;
                }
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
    let allows_items = items.is_empty() || matches!(stage, Stage::Dotfiles | Stage::Skills);
    ensure!(allows_items, "`{}` takes no items, only `dotfiles` & `skills` do", stage.name());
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
    let command_needs_sudo = missing.iter().any(|command| command.needs_sudo(macos));
    if stage.needs_sudo() || command_needs_sudo {
        host::validate_sudo("sudo access")?;
    }
    install_stage_commands(config, macos, &missing)?;
    run_stage(config, platform, stage, items)
}

// commands a single-stage run installs when missing from PATH
#[derive(Clone, Copy)]
enum StageCommand {
    Stow,
    Npx,
    Curl,
    FcCache,
}

impl StageCommand {
    fn for_stage(stage: Stage, macos: bool) -> &'static [Self] {
        match stage {
            Stage::Dotfiles => &[Self::Stow],
            Stage::Skills => &[Self::Npx],
            Stage::Fonts if macos => &[Self::Curl],
            Stage::Fonts => &[Self::Curl, Self::FcCache],
            _ => &[],
        }
    }

    fn executable(self) -> &'static str {
        match self {
            Self::Stow => "stow",
            Self::Npx => "npx",
            Self::Curl => "curl",
            Self::FcCache => "fc-cache",
        }
    }

    fn needs_sudo(self, macos: bool) -> bool {
        // only Linux APT installs need sudo, since npx uses fnm in $HOME & macOS uses Homebrew
        !macos && !matches!(self, Self::Npx)
    }
}

// install only the missing commands 1 stage needs instead of running the whole packages stage
fn install_stage_commands(config: &Config, macos: bool, missing: &[StageCommand]) -> Result<()> {
    let mut apt_packages = Vec::new();
    for &command in missing {
        match command {
            StageCommand::Npx => {
                if !fnm::is_installed()? {
                    run("Installing", "fnm", fnm::install)?;
                }
                let selector = config.tools.node.as_deref().unwrap_or("lts");
                if !fnm::is_version_installed(selector)? {
                    run("Installing", "Node.js", || fnm::install_version(selector))?;
                }
            }
            StageCommand::Stow if macos => {
                run("Installing", "stow", || homebrew::install_packages(&["stow".into()], &[]))?;
            }
            StageCommand::Stow => apt_packages.push("stow".to_owned()),
            StageCommand::Curl => apt_packages.push("curl".to_owned()),
            StageCommand::FcCache => apt_packages.push("fontconfig".to_owned()),
        }
    }
    if !apt_packages.is_empty() {
        run("Updating", "APT package metadata", apt::update)?;
        run("Installing", &apt_packages.join(", "), || apt::install(&apt_packages))?;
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
        Stage::Skills => apply_skills(&selected_skills(&config.skills, items)?),
        Stage::Programs if macos => Ok(()),
        Stage::Programs => linux::programs(&config.programs.linux),
        Stage::Desktop if macos => macos::desktop(config),
        Stage::Desktop => linux::desktop(config),
    }
}

fn apply_tools(tools: &Tools, arch: Arch) -> Result<()> {
    if let Some(selector) = tools.rust.as_deref() {
        let missing = !rustup::is_installed()?;
        if missing {
            run("Installing", "Rust toolchain", || rustup::install(selector))?;
        }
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
    if let Some(selector) = tools.go.as_deref() {
        let missing = !go::is_installed(selector, arch)?;
        if missing {
            run("Installing", "Go toolchain", || go::install_toolchain(selector, arch))?;
        }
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
        let mut found = None;
        for entry in skills {
            let short_name = entry.rsplit_once('@').map(|(_, name)| name);
            if entry == item || short_name == Some(item.as_str()) {
                found = Some(entry);
                break;
            }
        }
        let Some(entry) = found else {
            bail!("skill {item:?} is not configured, see `cozydot config get skills`");
        };
        selected.push(entry.clone());
    }
    Ok(selected)
}
