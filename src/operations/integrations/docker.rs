//! Configure Docker daemon logging in /etc/docker/daemon.json

use anyhow::{Context, Result};
use serde_json::{Map, Value};
use std::path::Path;

use crate::operations::host::{self, privileged_file};

const DAEMON_CONFIG: &str = "/etc/docker/daemon.json";

pub(crate) fn set_logging_driver(driver: &str, max_size: Option<&str>) -> Result<()> {
    host::require_cli("Docker", "docker")?;
    let mut daemon_config: Map<String, Value> = Map::new();
    if host::output("sudo", ["test", "-f", DAEMON_CONFIG])?.status.success() {
        let output = host::run("Docker daemon config read", "sudo", ["cat", DAEMON_CONFIG])?;
        let context = "Docker daemon config must be a JSON object";
        daemon_config = serde_json::from_slice(&output.stdout).context(context)?;
    }
    daemon_config.insert("log-driver".into(), Value::String(driver.to_owned()));
    if let Some(max_size) = max_size {
        let log_options = daemon_config.entry("log-opts").or_insert_with(|| Value::Object(Map::new()));
        let context = "Docker daemon config log-opts must be a JSON object";
        let log_options = log_options.as_object_mut().context(context)?;
        log_options.insert("max-size".into(), Value::String(max_size.to_owned()));
    }
    let mut bytes = serde_json::to_vec_pretty(&daemon_config).context("serialize Docker daemon configuration")?;
    bytes.push(b'\n');
    privileged_file::write(Path::new(DAEMON_CONFIG), &bytes, "Docker daemon config write")?;
    Ok(())
}
