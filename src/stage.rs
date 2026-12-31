//! Apply stages, their dependencies & sudo needs

use clap::ValueEnum;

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
