//! Install agent skills through the skills CLI

use anyhow::Result;

use crate::{
    operations::{host, toolchains::fnm},
    style::WARNING,
};

pub(crate) fn install(entries: &[String]) -> Result<()> {
    // npx runs a global `skills` install, else fetches it
    let fnm = fnm::find_executable()?;
    let (program, prefix) = match fnm.as_deref() {
        Some(fnm) if !host::has_executable_on_path("npx") => (fnm, &["exec", "--using=default", "--", "npx"][..]),
        _ => ("npx", &[][..]),
    };
    for entry in entries {
        // `skills add` parses owner/repo, repo@skill & URLs natively
        let skill_args = ["--yes", "skills", "add", entry, "--global", "--yes", "--full-depth"];
        let args = [prefix, &skill_args].concat();
        if let Err(error) = host::run(&format!("skill add {entry}"), program, args) {
            anstream::eprintln!("{WARNING}warning:{WARNING:#} failed to install skill {entry}: {error}");
        }
    }
    Ok(())
}
