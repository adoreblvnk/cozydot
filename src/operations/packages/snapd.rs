//! Enable / completely remove Ubuntu snapd & pin it off

use anyhow::{Context, Result};
use std::path::Path;

use crate::{
    operations::{
        host::{self, privileged_file},
        packages::apt,
    },
    paths,
};

const NO_SNAP_PIN: &str = "/etc/apt/preferences.d/nosnap.pref";

pub(crate) fn set_enabled(enabled: bool) -> Result<()> {
    if enabled {
        host::run("no-snap APT pin removal", "sudo", ["rm", "-f", NO_SNAP_PIN])?;
        apt::install(&["snapd".into()])?;
        host::run("snapd service enablement", "sudo", ["systemctl", "enable", "--now", "snapd.socket"])?;
        return Ok(());
    }

    let output = host::output("snap", ["list"])?;
    if output.status.success() {
        let output = std::str::from_utf8(&output.stdout).context("snap list returned non-UTF-8 output")?;
        let mut names = Vec::new();
        for line in output.lines().skip(1) {
            let name = line.split_ascii_whitespace().next().unwrap_or_default();
            names.push(name);
        }
        // sort snaps so snapd, bare & core are last
        names.sort_by_key(|name| matches!(*name, "snapd" | "bare") || name.starts_with("core"));
        for name in names {
            host::run("snap package removal", "sudo", ["snap", "remove", "--purge", name])?;
        }
    }
    for unit in ["snapd.socket", "snapd.service", "snapd.seeded.service"] {
        if host::is_systemd_unit_enabled_or_active(unit)? {
            host::run("snapd service disablement", "sudo", ["systemctl", "disable", "--now", unit])?;
        }
    }
    apt::purge(&["snapd".into()])?;
    let snap_home = paths::home()?.join("snap");
    let snap_path = snap_home.to_str().context("user snap directory path is not UTF-8")?;
    let args = ["rm", "-rf", "--", snap_path, "/snap", "/var/snap", "/var/lib/snapd"];
    host::run("snap data removal", "sudo", args)?;
    let pin = b"Package: snapd\nPin: release a=*\nPin-Priority: -10\n";
    privileged_file::write(Path::new(NO_SNAP_PIN), pin, "no-snap APT pin write")?;
    Ok(())
}
