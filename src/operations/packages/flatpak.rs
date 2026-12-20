//! Add Flathub & install / update user Flatpak apps

use crate::operations::host;
use anyhow::Result;

const FLATHUB_NAME: &str = "flathub";
const FLATHUB_REPO_URL: &str = "https://dl.flathub.org/repo/flathub.flatpakrepo";

pub fn add_flathub_remote() -> Result<()> {
    let args = ["--user", "remote-add", "--if-not-exists", FLATHUB_NAME, FLATHUB_REPO_URL];
    host::run("Flathub remote add", "flatpak", args)?;
    Ok(())
}

pub fn install(refs: &[String]) -> Result<()> {
    let mut args = vec!["--user", "install", "--noninteractive", "-y", "flathub"];
    args.extend(refs.iter().map(String::as_str));
    host::run("Flatpak application install", "flatpak", args)?;
    Ok(())
}

pub fn update() -> Result<()> {
    host::run("Flatpak update", "flatpak", ["--user", "update", "--noninteractive", "-y"])?;
    Ok(())
}
