//! Install agent skills through the skills CLI

use anyhow::{Result, ensure};

use crate::{
    operations::{host, toolchains::bun},
    style::WARNING,
};

pub(crate) fn install(entries: &[String]) -> Result<()> {
    // pass --bun so skills runs under Bun even when its launcher has a node shebang
    let bun = bun::find_executable()?;
    let (program, prefix) = match bun.as_deref() {
        Some(bun) if !host::has_executable_on_path("bunx") => (bun, &["x", "--bun"][..]),
        _ => ("bunx", &["--bun"][..]),
    };
    let mut failed = Vec::new();
    for entry in entries {
        // `skills add` parses owner/repo, repo@skill & URLs natively
        let args = [prefix, &["skills", "add", entry, "--global", "--yes", "--full-depth"]].concat();
        if let Err(error) = host::run(&format!("skill add {entry}"), program, args) {
            anstream::eprintln!("{WARNING}warning:{WARNING:#} failed to install skill {entry}: {error}");
            failed.push(entry.as_str());
        }
    }
    ensure!(failed.is_empty(), "failed to install skills: {}", failed.join(", "));
    Ok(())
}
