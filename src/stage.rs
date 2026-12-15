//! Apply stages, their dependencies, sudo needs & required commands

use clap::ValueEnum;

/// Stages in run order, each mapping to 1 top-level config key
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Stage {
    System,
    Packages,
    Tools,
    Fonts,
    Dotfiles,
    Skills,
    Programs,
    Desktop,
}

impl Stage {
    pub fn name(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Packages => "packages",
            Self::Tools => "tools",
            Self::Fonts => "fonts",
            Self::Dotfiles => "dotfiles",
            Self::Skills => "skills",
            Self::Programs => "programs",
            Self::Desktop => "desktop",
        }
    }

    /// Stage that must succeed first
    pub fn depends_on(self) -> Option<Self> {
        match self {
            Self::System => None,
            Self::Packages => Some(Self::System),
            Self::Skills => Some(Self::Tools),
            Self::Tools | Self::Fonts | Self::Dotfiles | Self::Programs | Self::Desktop => Some(Self::Packages),
        }
    }

    /// Whether the stage writes as root, eg apt, `/usr/local/go` & Docker config
    pub fn needs_sudo(self) -> bool {
        matches!(self, Self::System | Self::Packages | Self::Tools | Self::Programs)
    }

    /// Commands a single-stage run installs when missing from PATH
    pub fn commands(self) -> &'static [&'static str] {
        match self {
            Self::Dotfiles => &["stow"],
            Self::Skills => &["npx"],
            Self::Fonts if cfg!(target_os = "macos") => &["curl"],
            Self::Fonts => &["curl", "fc-cache"],
            _ => &[],
        }
    }
}
