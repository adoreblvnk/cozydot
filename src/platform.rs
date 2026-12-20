//! Detect host OS, Linux distro, desktop & CPU architecture

use anyhow::{Context, Result, bail, ensure};
use etc_os_release::OsRelease;
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Platform {
    pub identity: PlatformIdentity,
    pub distro_codename: String,
    pub desktop: DesktopKind,
    pub arch: Arch,
}

impl Platform {
    pub fn detect() -> Result<Self> {
        let uname = rustix::system::uname();
        let arch = uname.machine().to_str().context("uname machine architecture is not UTF-8")?;
        ensure!(!arch.is_empty(), "uname returned an empty machine architecture");
        let arch = Arch::normalize(arch)?;
        if cfg!(target_os = "macos") {
            if arch != Arch::Aarch64 {
                bail!("unsupported macOS architecture {:?}, only Apple Silicon (arm64) is supported", arch.as_str());
            }
            return Ok(Self {
                identity: PlatformIdentity::Macos,
                distro_codename: String::new(),
                desktop: DesktopKind::None,
                arch,
            });
        }
        let os = OsRelease::open().context("read os-release")?;
        let distro = Distro::from_os_release(os.id())?;
        let distro_codename = os.version_codename().unwrap_or_default().to_owned();
        if distro == Distro::Debian && !["trixie", "forky"].contains(&distro_codename.as_str()) {
            bail!("unsupported Debian release {distro_codename:?}, supported releases are trixie & newer");
        }
        // TODO: check minimum supported Ubuntu release version
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        Ok(Self {
            identity: PlatformIdentity::Linux { distro },
            distro_codename,
            desktop: DesktopKind::from_environment(&desktop),
            arch,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Ord, PartialOrd)]
pub enum Distro {
    Ubuntu,
    Debian,
}

impl Distro {
    fn from_os_release(value: &str) -> Result<Self> {
        match value {
            "ubuntu" => Ok(Self::Ubuntu),
            "debian" => Ok(Self::Debian),
            _ => bail!("unsupported distro {value:?}, supported distros: Debian, Ubuntu"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlatformIdentity {
    Macos,
    Linux { distro: Distro },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DesktopKind {
    None,
    Gnome,
}

impl DesktopKind {
    fn from_environment(value: &str) -> Self {
        // XDG_CURRENT_DESKTOP may be vendor-prefixed / hold multiple desktop names
        if value.to_ascii_lowercase().contains("gnome") { Self::Gnome } else { Self::None }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Gnome => "gnome",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Ord, PartialOrd, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Arch {
    X86_64,
    Aarch64,
}

impl Arch {
    pub fn normalize(value: &str) -> Result<Self> {
        match value {
            "x86_64" | "amd64" => Ok(Self::X86_64),
            "aarch64" | "arm64" => Ok(Self::Aarch64),
            _ => bail!("unsupported architecture {value:?}, supported architectures: x86_64, aarch64"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
        }
    }

    pub fn debian(self) -> &'static str {
        match self {
            Self::X86_64 => "amd64",
            Self::Aarch64 => "arm64",
        }
    }
}
