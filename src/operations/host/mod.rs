//! Subprocess runners, curl wrapper & executable checks

pub(crate) mod git_identity;
pub(crate) mod privileged_file;
pub(crate) mod shell;
pub(crate) mod snapd;

use std::{
    ffi::{OsStr, OsString},
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Output},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};

use crate::style::STATUS;

pub(crate) fn output(program: &str, args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Result<Output> {
    let mut command = Command::new(program);
    command.args(args);
    command.output().with_context(|| format!("start command {command:?}"))
}

pub(crate) fn run(label: &str, program: &str, args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Result<Output> {
    let output = output(program, args)?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = stderr.trim();
        if !stderr.is_empty() {
            bail!("{label}: {program} failed ({})\n--- stderr\n{stderr}", output.status);
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stdout = stdout.trim();
        if !stdout.is_empty() {
            // some tools (eg dpkg & brew) report failure diagnostics on stdout rather than stderr
            bail!("{label}: {program} failed ({})\n--- stdout\n{stdout}", output.status);
        }
        bail!("{label}: {program} failed ({})", output.status);
    }
    Ok(output)
}

pub(crate) fn require_cli(label: &str, program: &str) -> Result<()> {
    let version_check = run(&format!("{label} CLI version check"), program, ["--version"]);
    version_check.with_context(|| format!("{label} integration requires an existing usable {program} CLI"))?;
    Ok(())
}

pub(crate) fn curl(label: &str, url: &str, args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Result<Output> {
    let options = ["--location", "--fail", "--silent", "--show-error", "--retry", "3", "--retry-all-errors"];
    let mut curl_args = options.map(OsString::from).to_vec();
    for arg in args {
        curl_args.push(arg.as_ref().to_os_string());
    }
    // keep URL after `--` so a leading hyphen can't become a curl option
    curl_args.extend([OsString::from("--"), OsString::from(url)]);
    run(label, "curl", curl_args)
}

pub(crate) fn has_executable_on_path(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else { return false };
    // follow symlinks so symlinked executables on PATH count
    let is_exec = |p: &Path| fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    std::env::split_paths(&path).any(|dir| is_exec(&dir.join(name)))
}

pub(crate) fn temp_path(stem: &str, suffix: &str) -> Result<tempfile::TempPath> {
    let file = tempfile::Builder::new().prefix(stem).suffix(suffix).tempfile().context("create temporary file")?;
    Ok(file.into_temp_path())
}

// managed installers must publish a real executable rather than a symlink
pub(crate) fn is_regular_executable(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file() && m.permissions().mode() & 0o111 != 0)
}

// convert an executable Path to UTF-8 for host::run / host::output
pub(crate) fn path_program(path: &Path, description: &str) -> Result<String> {
    path.to_str().map(str::to_owned).with_context(|| format!("{description} is not UTF-8: {}", path.display()))
}

pub(crate) fn require_regular_executable(path: &Path, description: &str, unavailable: &str) -> Result<String> {
    ensure!(is_regular_executable(path), "{unavailable}");
    path_program(path, description)
}

/// Stdout as 1 line without its trailing newline, rejecting empty / multiline stdout
pub(crate) fn stdout_line<'a>(bytes: &'a [u8], command: &str) -> Result<&'a str> {
    let output = std::str::from_utf8(bytes).with_context(|| format!("{command} returned non-UTF-8 output"))?;
    let record = output.strip_suffix('\n').unwrap_or(output);
    ensure!(!record.is_empty() && !record.contains('\n'), "{command} returned malformed record output");
    Ok(record)
}

pub(crate) fn is_systemd_unit_enabled_or_active(unit: &str) -> Result<bool> {
    // disabled but still-running units must be stopped too
    let enabled = output("systemctl", ["is-enabled", unit])?.status.success();
    let active = output("systemctl", ["is-active", unit])?.status.success();
    Ok(enabled || active)
}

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

// cache sudo credentials up front & refresh them in the background so long runs do not re-prompt
pub(crate) fn validate_sudo(subject: &str) -> Result<()> {
    run("sudo access validation", "sudo", ["-v"])?;
    anstream::eprintln!("{STATUS}✓{STATUS:#} Validating {subject}");
    thread::spawn(|| {
        loop {
            // TODO: measure whether a longer refresh interval (eg 3-5m) works across sudo timeout configs
            thread::sleep(Duration::from_secs(60));
            let _ = Command::new("sudo").args(["-n", "-v"]).output();
        }
    });
    Ok(())
}

pub(crate) fn effective_username() -> Result<String> {
    // use effective UID from NSS instead of user-controlled env vars
    let uid = rustix::process::geteuid().as_raw();
    let output = run("effective user query", "getent", ["passwd", &uid.to_string()])?;
    let record = stdout_line(&output.stdout, "getent passwd")?;
    let fields: Vec<&str> = record.split(':').collect();
    let valid = fields.len() == 7 && !fields[0].is_empty() && fields[2].parse::<u32>().ok() == Some(uid);
    ensure!(valid, "getent passwd returned a malformed effective-user record");
    Ok(fields[0].to_owned())
}
