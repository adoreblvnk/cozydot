//! Write root-owned files via sudo install & rename

use std::{io::Write, path::Path};

use anyhow::{Context, Result};

use super::{output, run};

pub(crate) fn write(destination: &Path, contents: &[u8], label: &str) -> Result<()> {
    // write to a local temp file first so sudo only copies complete bytes
    let mut file = tempfile::Builder::new().prefix("privileged-write").tempfile().context("create staging file")?;
    file.write_all(contents).context("write local staging file")?;
    file.as_file().sync_all().context("sync local staging file")?;
    let local = file.into_temp_path();
    let parent = destination.parent().context("privileged write destination has no parent")?;
    let file_name = destination.file_name().context("privileged write destination has no filename")?.to_string_lossy();
    let nonce = local.file_name().unwrap_or_default().to_string_lossy();
    let staged = parent.join(format!(".{file_name}.{nonce}.tmp"));
    let parent_path = parent.to_str().context("privileged write parent is not UTF-8")?;
    let local_path = local.to_str().context("privileged write staging file path is not UTF-8")?;
    let staged_path = staged.to_str().context("privileged write staged path is not UTF-8")?;
    let destination_path = destination.to_str().context("privileged write destination is not UTF-8")?;

    // create missing parent directory as root:root 0755 before staging inside it
    let install_d = ["install", "-d", "-o", "root", "-g", "root", "-m", "0755", "--", parent_path];
    run(label, "sudo", install_d)?;
    // stage beside target & rename atomically so partial writes never replace the destination
    let result = stage_and_rename(label, local_path, staged_path, destination_path, parent_path);
    if result.is_err() {
        // staging cleanup is best effort so the original failure is kept
        let _ = output("sudo", ["rm", "-f", "--", staged_path]);
    }
    result
}

fn stage_and_rename(label: &str, local: &str, staged: &str, destination: &str, parent: &str) -> Result<()> {
    let install_file = ["install", "-o", "root", "-g", "root", "-m", "0644", "--", local, staged];
    run(label, "sudo", install_file)?;
    run(label, "sudo", ["sync", "--", staged])?;
    run(label, "sudo", ["test", "!", "-d", destination])?;
    run(label, "sudo", ["mv", "-fT", "--", staged, destination])?;
    run(label, "sudo", ["sync", "--", parent])?;
    Ok(())
}
