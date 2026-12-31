//! Add Flathub & install / update user Flatpak apps

use anyhow::Result;

use crate::operations::host;

pub fn add_flathub_remote() -> Result<()> {
    let url = "https://dl.flathub.org/repo/flathub.flatpakrepo";
    host::run("Flathub remote add", "flatpak", ["--user", "remote-add", "--if-not-exists", "flathub", url])?;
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
