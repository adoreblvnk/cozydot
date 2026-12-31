//! Merge & install Homebrew formulae & casks

use anyhow::Result;

use crate::{
    config::{Homebrew, HomebrewPackages},
    operations::packages::homebrew,
    spinner::run,
};

pub(super) fn apply(base: &Homebrew, extra: &HomebrewPackages, ensure_stow: bool) -> Result<()> {
    let mut formulae = base.formulae.clone();
    formulae.extend_from_slice(&extra.formulae);
    let mut casks = base.casks.clone();
    casks.extend_from_slice(&extra.casks);
    // dotfiles on macOS require Stow even when it is absent from configured formulae
    if ensure_stow && !formulae.iter().any(|formula| formula == "stow") {
        formulae.push("stow".into());
    }
    if formulae.is_empty() && casks.is_empty() {
        return Ok(());
    }
    if !homebrew::is_installed()? {
        run("Installing", "Homebrew", homebrew::install)?;
    }
    if homebrew::any_missing(&formulae, &casks)? {
        run("Installing", "Homebrew packages", || homebrew::install_packages(&formulae, &casks))?;
    }
    Ok(())
}
