//! Add the current user to Linux system groups (sudo, docker, libvirt)

use anyhow::{Result, ensure};

use super::{run, stdout_line};

pub(crate) fn ensure_in_group(label: &str, group: &str) -> Result<()> {
    let username = effective_username()?;
    let groups = run(&format!("{label} group membership query"), "id", ["-nG", "--", &username])?;
    if stdout_line(&groups.stdout, "id -nG")?.split_ascii_whitespace().any(|current| current == group) {
        return Ok(());
    }
    run(&format!("{label} group creation"), "sudo", ["groupadd", "-f", group])?;
    run(&format!("{label} group membership"), "sudo", ["usermod", "-aG", group, "--", username.as_str()])?;
    Ok(())
}

fn effective_username() -> Result<String> {
    // use effective UID from NSS instead of user-controlled env vars
    let uid = rustix::process::geteuid().as_raw();
    let output = run("effective user query", "getent", ["passwd", &uid.to_string()])?;
    let record = stdout_line(&output.stdout, "getent passwd")?;
    let fields: Vec<&str> = record.split(':').collect();
    let valid = fields.len() == 7 && !fields[0].is_empty() && fields[2].parse::<u32>().ok() == Some(uid);
    ensure!(valid, "getent passwd returned a malformed effective-user record");
    Ok(fields[0].to_owned())
}
