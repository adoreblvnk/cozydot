//! Apply GNOME gsettings, default terminal & Shell extensions

use std::{collections::HashMap, fs, io::Write};

use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use serde::Deserialize;

use crate::{
    config::{Gnome, Theme},
    operations::host::{self, stdout_line},
    style::WARNING,
};

#[derive(PartialEq)]
pub(crate) enum Outcome {
    Completed,
    LoginRequired,
}

const GNOME_MEDIA_KEYS: &str = "org.gnome.settings-daemon.plugins.media-keys";
const TERMINAL_SHORTCUT: &str = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/cozydot-terminal/";

pub(crate) fn apply_settings(gnome: &Gnome) -> Result<()> {
    if let Some(button_layout) = &gnome.button_layout {
        gsettings_set("org.gnome.desktop.wm.preferences", "button-layout", &format!("'{button_layout}'"))?;
    }
    if let Some(center) = gnome.center_new_windows {
        gsettings_set("org.gnome.mutter", "center-new-windows", if center { "true" } else { "false" })?;
    }
    if let Some(files) = &gnome.files {
        let schema = "org.gtk.gtk4.Settings.FileChooser";
        if let Some(hidden) = files.show_hidden_files {
            gsettings_set(schema, "show-hidden", if hidden { "true" } else { "false" })?;
        }
        if let Some(folders_first) = files.sort_folders_first {
            gsettings_set(schema, "sort-directories-first", if folders_first { "true" } else { "false" })?;
        }
    }
    if let Some(idle) = &gnome.idle {
        if let Some(timeout) = idle.timeout.as_deref() {
            let seconds = humantime::parse_duration(timeout)?.as_secs();
            gsettings_set("org.gnome.desktop.session", "idle-delay", &format!("uint32 {seconds}"))?;
        }
        if idle.disable_ac_suspend {
            gsettings_set("org.gnome.settings-daemon.plugins.power", "sleep-inactive-ac-type", "'nothing'")?;
        }
    }
    if let Some(keyboard) = &gnome.keyboard {
        let schema = "org.gnome.desktop.peripherals.keyboard";
        if let Some(delay) = keyboard.delay {
            gsettings_set(schema, "delay", &format!("uint32 {delay}"))?;
        }
        if let Some(interval) = keyboard.repeat_interval {
            gsettings_set(schema, "repeat-interval", &format!("uint32 {interval}"))?;
        }
    }
    Ok(())
}

pub(crate) fn set_color_scheme(color_scheme: Theme) -> Result<()> {
    let value = match color_scheme {
        Theme::Light => "'prefer-light'",
        Theme::Dark => "'prefer-dark'",
    };
    gsettings_set("org.gnome.desktop.interface", "color-scheme", value)
}

pub(crate) fn set_terminal(executable: &str) -> Result<()> {
    ensure!(host::has_executable_on_path(executable), "desktop terminal executable {executable:?} is unavailable");
    let config_home = crate::paths::config_home()?;
    fs::create_dir_all(&config_home)?;
    let target = format!("{executable}.desktop");
    let mut entry = target.clone();
    'find: for dir in ["/usr/share/applications", "/usr/local/share/applications"] {
        if let Ok(entries) = fs::read_dir(dir) {
            for item in entries.flatten() {
                let name = item.file_name();
                let name = name.to_string_lossy();
                if name == target || name.ends_with(&format!(".{target}")) {
                    entry = name.into_owned();
                    break 'find;
                }
            }
        }
    }
    let mut temp = tempfile::NamedTempFile::with_prefix_in(".xdg-terminals.", &config_home)?;
    writeln!(temp, "{entry}")?;
    temp.as_file_mut().sync_all()?;
    temp.persist(config_home.join("xdg-terminals.list"))?;
    fs::File::open(config_home)?.sync_all()?;

    // Ubuntu provides this media key while default GNOME needs a custom binding
    let terminal_key = host::output("/usr/bin/gsettings", ["get", GNOME_MEDIA_KEYS, "terminal"]);
    if terminal_key.is_ok_and(|output| output.status.success()) {
        return Ok(());
    }
    let output = host::run("gsettings get", "/usr/bin/gsettings", ["get", GNOME_MEDIA_KEYS, "custom-keybindings"])?;
    let keybindings = stdout_line(&output.stdout, "gsettings get custom-keybindings")?;
    let quoted_path = format!("'{TERMINAL_SHORTCUT}'");
    // gsettings renders an empty string array as [] / @as []
    let updated = if keybindings.contains(&quoted_path) {
        None
    } else if matches!(keybindings, "[]" | "@as []") {
        Some(format!("[{quoted_path}]"))
    } else if let Some(existing) = keybindings.strip_prefix('[').and_then(|value| value.strip_suffix(']')) {
        Some(format!("[{existing}, {quoted_path}]"))
    } else {
        bail!("gsettings get custom-keybindings returned malformed output");
    };

    let schema = format!("{GNOME_MEDIA_KEYS}.custom-keybinding:{TERMINAL_SHORTCUT}");
    // complete the binding before publishing its path to GNOME
    gsettings_set(&schema, "name", "'Terminal'")?;
    gsettings_set(&schema, "command", "'xdg-terminal-exec'")?;
    gsettings_set(&schema, "binding", "'<Primary><Alt>T'")?;
    if let Some(updated) = updated {
        gsettings_set(GNOME_MEDIA_KEYS, "custom-keybindings", &updated)?;
    }
    Ok(())
}

pub(crate) fn gsettings_set(schema: &str, key: &str, value: &str) -> Result<()> {
    host::run("gsettings set", "/usr/bin/gsettings", ["set", schema, key, value])?;
    Ok(())
}

pub(crate) fn apply_extensions(extensions: &[String]) -> Result<Outcome> {
    let mut outcome = Outcome::Completed;
    for uuid in extensions {
        match install_or_enable_extension(uuid) {
            Ok(Outcome::LoginRequired) => outcome = Outcome::LoginRequired,
            Ok(Outcome::Completed) => {}
            Err(error) => {
                anstream::eprintln!("{WARNING}warning:{WARNING:#} failed to apply GNOME extension {uuid}: {error}");
            }
        }
    }
    Ok(outcome)
}

pub(crate) fn apply_app_indicator() -> Result<Outcome> {
    // Ubuntu ships its own AppIndicator extension, so avoid installing a duplicate
    if host::output("gnome-extensions", ["info", "ubuntu-appindicators@ubuntu.com"])?.status.success() {
        return Ok(Outcome::Completed);
    }
    match install_or_enable_extension("appindicatorsupport@rgcjonas.gmail.com") {
        Ok(Outcome::LoginRequired) => return Ok(Outcome::LoginRequired),
        Ok(Outcome::Completed) => {}
        Err(error) => {
            anstream::eprintln!("{WARNING}warning:{WARNING:#} failed to apply AppIndicator: {error}");
        }
    }
    Ok(Outcome::Completed)
}

pub(crate) fn apply_dash_to_dock() -> Result<Outcome> {
    match install_or_enable_extension("dash-to-dock@micxgx.gmail.com") {
        Ok(Outcome::LoginRequired) => return Ok(Outcome::LoginRequired),
        Ok(Outcome::Completed) => {}
        Err(error) => {
            anstream::eprintln!("{WARNING}warning:{WARNING:#} failed to apply Dash to Dock: {error}");
            return Ok(Outcome::Completed);
        }
    }
    for (key, value) in [
        ("dock-position", "'BOTTOM'"),
        ("dash-max-icon-size", "32"),
        ("dock-fixed", "false"),
        ("autohide", "true"),
        ("require-pressure-to-show", "false"),
        ("intellihide", "true"),
        ("intellihide-mode", "'FOCUS_APPLICATION_WINDOWS'"),
        ("extend-height", "false"),
        ("click-action", "'minimize-or-previews'"),
    ] {
        let path = format!("/org/gnome/shell/extensions/dash-to-dock/{key}");
        if let Err(error) = host::run("dconf write", "dconf", ["write", &path, value]) {
            anstream::eprintln!("{WARNING}warning:{WARNING:#} failed to write Dash to Dock setting {key}: {error}");
        }
    }
    Ok(Outcome::Completed)
}

pub(crate) fn apply_rounded_window_corners() -> Result<Outcome> {
    // Rounded Window Corners Native follows libadwaita & gtk.css automatically
    match install_or_enable_extension("rounded-window-corners@ztrahmet.github.io") {
        Ok(Outcome::LoginRequired) => return Ok(Outcome::LoginRequired),
        Ok(Outcome::Completed) => {}
        Err(error) => {
            anstream::eprintln!("{WARNING}warning:{WARNING:#} failed to apply Rounded Window Corners: {error}");
        }
    }
    Ok(Outcome::Completed)
}

fn install_or_enable_extension(uuid: &str) -> Result<Outcome> {
    // UUIDs enter request URLs & archive names, so accept only GNOME's path-safe form
    let valid = Regex::new(r"^[A-Za-z0-9._-]+@[A-Za-z0-9._-]+$")?.is_match(uuid);
    ensure!(valid, "invalid GNOME extension UUID {uuid:?}");
    if host::output("gnome-extensions", ["info", uuid])?.status.success() {
        host::run("GNOME extension enable", "gnome-extensions", ["enable", uuid])?;
        return Ok(Outcome::Completed);
    }

    let endpoint = format!("https://extensions.gnome.org/extension-info/?uuid={uuid}");
    let metadata = host::curl("GNOME extension metadata", &endpoint, std::iter::empty::<&str>())?;
    let shell = host::run("GNOME extension shell version", "gnome-shell", ["--version"])?;
    let shell_line = host::stdout_line(&shell.stdout, "gnome-shell --version")?;
    let version_re = Regex::new(r"^[0-9]+(\.[0-9]+)*$")?;
    let mut shell_version = None;
    for token in shell_line.split_whitespace() {
        let candidate = token.trim_matches(|character: char| !character.is_ascii_digit() && character != '.');
        if version_re.is_match(candidate) {
            shell_version = Some(candidate);
            break;
        }
    }
    let Some(shell_version) = shell_version else { bail!("GNOME Shell version output has no numeric version") };

    #[derive(Deserialize)]
    struct Response {
        shell_version_map: HashMap<String, ExtensionVersion>,
    }

    #[derive(Deserialize)]
    struct ExtensionVersion {
        version: u64,
    }

    let metadata = std::str::from_utf8(&metadata.stdout).context("GNOME extension metadata is not UTF-8")?;
    let response: Response = serde_json::from_str(metadata).context("parse GNOME extension JSON")?;
    let mut candidate = shell_version;
    // metadata may list the full shell version / a shorter parent
    let version = loop {
        if let Some(extension) = response.shell_version_map.get(candidate) {
            break extension.version;
        }
        let Some((parent, _)) = candidate.rsplit_once('.') else {
            bail!("GNOME response has no extension version for shell {shell_version}");
        };
        candidate = parent;
    };

    let archive = host::temp_path("gnome-extension", ".zip")?;
    let archive_path = archive.to_string_lossy();
    // extension archive names omit @ although metadata UUIDs retain it
    let name = uuid.replace('@', "");
    let url = format!("https://extensions.gnome.org/extension-data/{name}.v{version}.shell-extension.zip");
    host::curl("GNOME extension download", &url, ["--output", &archive_path])?;
    host::run("GNOME extension install", "gnome-extensions", ["install", "--force", &archive_path])?;
    // GNOME only finds newly installed extensions after next login
    Ok(Outcome::LoginRequired)
}
