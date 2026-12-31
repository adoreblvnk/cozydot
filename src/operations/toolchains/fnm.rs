//! Install fnm & manage Node.js versions

use anyhow::{Context, Result, ensure};

use crate::{
    operations::{
        host::shell::append_shell_rc,
        host::{self, is_regular_executable, path_program, temp_path},
        packages::homebrew,
    },
    paths,
};

// on Linux fnm lives in ~/.local/share/fnm (not on default PATH), while macOS installs it via Homebrew
const FNM_BASH_INIT: &str = r#"FNM_PATH="$HOME/.local/share/fnm"
if [ -d "$FNM_PATH" ]; then
  export PATH="$FNM_PATH:$PATH"
  eval "$(fnm env --use-on-cd --shell bash)"
fi"#;
const FNM_ZSH_INIT: &str = r#"eval "$(fnm env --use-on-cd --shell zsh)""#;

pub fn is_installed() -> Result<bool> {
    Ok(find_executable()?.is_some())
}

pub(crate) fn is_version_installed(selector: &str) -> Result<bool> {
    let Some(fnm) = find_executable()? else { return Ok(false) };
    let output = host::output(&fnm, ["current"])?;
    if !output.status.success() {
        return Ok(false);
    }
    let stdout = std::str::from_utf8(&output.stdout).unwrap_or("").trim();
    if stdout.is_empty() || stdout == "none" {
        return Ok(false);
    }
    if selector == "lts" || selector == "latest" {
        return Ok(true);
    }
    Ok(stdout == selector || stdout.trim_start_matches('v') == selector)
}

pub fn install() -> Result<()> {
    if cfg!(target_os = "macos") {
        homebrew::install_packages(&["fnm".to_owned()], &[])?;
        return append_shell_rc(FNM_ZSH_INIT);
    }

    let install_dir = paths::home()?.join(".local/share/fnm");
    let fnm_path = install_dir.join("fnm");
    let installer = temp_path("fnm-install", "")?;
    let path = installer.to_str().context("fnm installer path is not UTF-8")?;
    let install_path = install_dir.to_str().context("fnm install directory path is not UTF-8")?;
    host::curl("fnm installer download", "https://fnm.vercel.app/install", ["--output", path])?;
    // pin --install-dir so fnm lands where FNM_BASH_INIT & find_executable expect it regardless of XDG_DATA_HOME,
    // and skip installer shell edits because cozydot owns the profile snippet
    host::run("fnm install", "bash", [path, "--install-dir", install_path, "--skip-shell"])?;
    ensure!(is_regular_executable(&fnm_path), "fnm installer did not publish executable {}", fnm_path.display());
    append_shell_rc(FNM_BASH_INIT)
}

pub(crate) fn install_version(selector: &str) -> Result<()> {
    let fnm = find_executable()?.context("fnm install: fnm is unavailable after install")?;
    if selector == "lts" {
        host::run("fnm install", &fnm, ["install", "--progress", "never", "--lts"])?;
    } else {
        host::run("fnm install", &fnm, ["install", "--progress", "never", "--", selector])?;
    }
    host::run("fnm default", &fnm, ["default", "--", if selector == "lts" { "lts-latest" } else { selector }])?;
    Ok(())
}

pub(crate) fn find_executable() -> Result<Option<String>> {
    if cfg!(target_os = "macos") {
        return homebrew::executable_path("fnm", "fnm").map(Some);
    }
    let managed = paths::home()?.join(".local/share/fnm/fnm");
    if is_regular_executable(&managed) {
        return path_program(&managed, "managed fnm executable path").map(Some);
    }
    Ok(None)
}
