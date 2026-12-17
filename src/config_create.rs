//! Interactive wizard that filters bundled defaults into a minimal config.yaml

use crate::{
    bundle::{self, Preset},
    config::{self, Config},
    paths,
    stage::Stage,
    style::STATUS,
};
use anyhow::{Context, Result, bail, ensure};
use clap::ValueEnum;
use inquire::{Confirm, InquireError, MultiSelect, Select};
use std::{
    fmt, fs,
    io::{self, IsTerminal},
    path::{Path, PathBuf},
};
use yaml_serde::{Mapping, Value};

const PAGE_SIZE: usize = 12;
const SELECT_HELP: &str = "↑/↓ or j/k to move, Enter to confirm, Ctrl-C to cancel";
const MULTI_HELP: &str = "↑/↓ or j/k to move, Space to toggle, Enter to confirm, Ctrl-C to cancel";

#[derive(Clone, Copy)]
enum Profile {
    Default,
    Preset(Preset),
}

impl Profile {
    fn all() -> Vec<Self> {
        let mut profiles = vec![Self::Default];
        profiles.extend(Preset::value_variants().iter().copied().map(Self::Preset));
        profiles
    }

    fn overlay(self) -> Result<Value> {
        match self {
            Self::Default => Ok(Value::Null),
            Self::Preset(preset) => config::parse_yaml(preset.yaml()).context("parse bundled preset"),
        }
    }
}

impl fmt::Display for Profile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Default => f.write_str("Default workstation"),
            Self::Preset(Preset::Cli) => f.write_str("CLI / WSL"),
            Self::Preset(Preset::Vm) => f.write_str("VM"),
        }
    }
}

/// Interactively create `~/.config/cozydot/config.yaml` with only differences from defaults
/// Returns `Ok(None)` when the user cancels without writing
pub(crate) fn create() -> Result<Option<PathBuf>> {
    let root = paths::config_dir()?;
    let path = root.join("config.yaml");
    if fs::symlink_metadata(&path).is_ok() {
        bail!("{} already exists, remove it first", path.display());
    }
    ensure!(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        "config create requires an interactive terminal; use `cozydot config use <preset>` or `cozydot config set` instead"
    );

    let defaults = config::parse_yaml(config::DEFAULTS).context("parse bundled defaults")?;
    let Some(profile) = prompt_or_cancel(
        Select::new("Base profile:", Profile::all()).with_vim_mode(true).with_help_message(SELECT_HELP).prompt(),
    )?
    else {
        return Ok(None);
    };
    let mut target = config::merged(profile.overlay()?)?;

    let stage_names: Vec<&str> = Stage::value_variants().iter().map(|stage| stage.name()).collect();
    let default_stages: Vec<usize> = stage_names
        .iter()
        .enumerate()
        .filter(|(_, name)| stage_enabled(&target, name))
        .map(|(index, _)| index)
        .collect();
    let Some(chosen_stages) = prompt_or_cancel(
        MultiSelect::new("Stages:", stage_names.clone())
            .with_default(&default_stages)
            .with_page_size(PAGE_SIZE)
            .with_vim_mode(true)
            .with_help_message(MULTI_HELP)
            .prompt(),
    )?
    else {
        return Ok(None);
    };

    for name in &stage_names {
        if !chosen_stages.contains(name) {
            remove_key(&mut target, &[name]);
        }
    }

    if chosen_stages.contains(&"packages") && prompt_packages(&defaults, &mut target)?.is_none() {
        return Ok(None);
    }
    if chosen_stages.contains(&"tools") && prompt_tools(&defaults, &mut target)?.is_none() {
        return Ok(None);
    }
    if chosen_stages.contains(&"fonts")
        && prompt_and_set_list("Nerd Fonts:", &defaults, &mut target, &["fonts", "nerd"])?.is_none()
    {
        return Ok(None);
    }
    if chosen_stages.contains(&"dotfiles") {
        if prompt_and_set_list("Dotfiles (all platforms):", &defaults, &mut target, &["dotfiles", "all"])?.is_none() {
            return Ok(None);
        }
        let (os_key, os_label) =
            if cfg!(target_os = "macos") { ("macos", "Dotfiles (macOS):") } else { ("linux", "Dotfiles (Linux):") };
        if prompt_and_set_list(os_label, &defaults, &mut target, &["dotfiles", os_key])?.is_none() {
            return Ok(None);
        }
    }
    if chosen_stages.contains(&"skills")
        && prompt_and_set_list("Agent skills:", &defaults, &mut target, &["skills"])?.is_none()
    {
        return Ok(None);
    }
    if chosen_stages.contains(&"programs")
        && !cfg!(target_os = "macos")
        && prompt_linux_programs(&defaults, &mut target)?.is_none()
    {
        return Ok(None);
    }

    let yaml = render_diff(&defaults, &target)?;
    anstream::println!("\n{STATUS}Preview ({}){STATUS:#}\n{yaml}", path.display());
    let Some(confirmed) =
        prompt_or_cancel(Confirm::new(&format!("Write {}?", path.display())).with_default(true).prompt())?
    else {
        return Ok(None);
    };
    if !confirmed {
        return Ok(None);
    }
    bundle::write_file(&root, Path::new("config.yaml"), yaml.as_bytes(), 0o644)?;
    Ok(Some(path))
}

fn prompt_packages(defaults: &Value, target: &mut Value) -> Result<Option<()>> {
    if prompt_and_set_list("Homebrew formulae:", defaults, target, &["packages", "homebrew", "formulae"])?.is_none() {
        return Ok(None);
    }
    if prompt_and_set_list("Homebrew casks:", defaults, target, &["packages", "homebrew", "casks"])?.is_none() {
        return Ok(None);
    }

    if cfg!(target_os = "macos") {
        if prompt_and_set_list(
            "macOS Homebrew formulae:",
            defaults,
            target,
            &["packages", "macos", "homebrew", "formulae"],
        )?
        .is_none()
        {
            return Ok(None);
        }
        if prompt_and_set_list("macOS Homebrew casks:", defaults, target, &["packages", "macos", "homebrew", "casks"])?
            .is_none()
        {
            return Ok(None);
        }
    } else {
        if prompt_and_set_list("APT packages:", defaults, target, &["packages", "linux", "apt", "install"])?.is_none() {
            return Ok(None);
        }
        if prompt_apt_repos(defaults, target)?.is_none() {
            return Ok(None);
        }
        if prompt_and_set_list("Flatpak apps:", defaults, target, &["packages", "linux", "flatpak", "apps"])?.is_none()
        {
            return Ok(None);
        }
    }
    Ok(Some(()))
}

fn prompt_apt_repos(defaults: &Value, target: &mut Value) -> Result<Option<()>> {
    let path = &["packages", "linux", "apt", "repos"];
    let default_repos = get_path(defaults, path).and_then(Value::as_sequence).cloned().unwrap_or_default();
    let current_repos = get_path(target, path).and_then(Value::as_sequence).cloned().unwrap_or_default();
    let names: Vec<String> = default_repos.iter().filter_map(repo_name).collect();
    if names.is_empty() {
        return Ok(Some(()));
    }
    let current_names: Vec<String> = current_repos.iter().filter_map(repo_name).collect();
    let checked: Vec<usize> =
        names.iter().enumerate().filter(|(_, name)| current_names.contains(name)).map(|(i, _)| i).collect();
    let Some(chosen) = prompt_or_cancel(
        MultiSelect::new("APT repositories:", names)
            .with_default(&checked)
            .with_page_size(PAGE_SIZE)
            .with_vim_mode(true)
            .with_help_message(MULTI_HELP)
            .prompt(),
    )?
    else {
        return Ok(None);
    };
    let selected: Vec<Value> =
        default_repos.into_iter().filter(|repo| repo_name(repo).is_some_and(|name| chosen.contains(&name))).collect();
    set_path(target, path, Value::Sequence(selected));
    Ok(Some(()))
}

fn prompt_tools(defaults: &Value, target: &mut Value) -> Result<Option<()>> {
    // every string-valued key under `defaults.tools` is a language toolchain
    let runtimes: Vec<String> = get_path(defaults, &["tools"])
        .and_then(Value::as_mapping)
        .map(|map| {
            map.iter()
                .filter_map(|(key, val)| val.is_string().then(|| key.as_str().map(str::to_owned)).flatten())
                .collect()
        })
        .unwrap_or_default();
    if runtimes.is_empty() {
        return Ok(Some(()));
    }
    let checked: Vec<usize> = runtimes
        .iter()
        .enumerate()
        .filter(|(_, key)| get_path(target, &["tools", key]).is_some_and(|value| !value.is_null()))
        .map(|(i, _)| i)
        .collect();
    let Some(chosen) = prompt_or_cancel(
        MultiSelect::new("Toolchains:", runtimes.clone())
            .with_default(&checked)
            .with_page_size(PAGE_SIZE)
            .with_vim_mode(true)
            .with_help_message(MULTI_HELP)
            .prompt(),
    )?
    else {
        return Ok(None);
    };
    for key in &runtimes {
        if !chosen.contains(key) {
            remove_key(target, &["tools", key]);
        } else if get_path(target, &["tools", key]).is_none()
            && let Some(default_val) = get_path(defaults, &["tools", key]).cloned()
        {
            set_path(target, &["tools", key], default_val);
        }
    }
    if chosen.iter().any(|key| key == "node") {
        if prompt_and_set_list("Global npm packages:", defaults, target, &["tools", "npm"])?.is_none() {
            return Ok(None);
        }
    } else {
        set_string_list(target, &["tools", "npm"], Vec::new());
    }
    Ok(Some(()))
}

fn prompt_linux_programs(defaults: &Value, target: &mut Value) -> Result<Option<()>> {
    // derive opt-in group toggles from Linux programs defining a boolean `group` key in defaults
    let programs: Vec<String> = get_path(defaults, &["programs", "linux"])
        .and_then(Value::as_mapping)
        .map(|map| {
            map.iter()
                .filter_map(|(key, val)| {
                    val.get("group").and_then(Value::as_bool).and_then(|_| key.as_str().map(str::to_owned))
                })
                .collect()
        })
        .unwrap_or_default();
    if programs.is_empty() {
        return Ok(Some(()));
    }
    let labels: Vec<String> = programs.iter().map(|name| format!("{name}.group")).collect();
    let checked: Vec<usize> = programs
        .iter()
        .enumerate()
        .filter(|(_, name)| {
            get_path(target, &["programs", "linux", name, "group"]).and_then(Value::as_bool).unwrap_or(false)
        })
        .map(|(i, _)| i)
        .collect();
    let Some(chosen) = prompt_or_cancel(
        MultiSelect::new("Linux privileged groups (opt-in):", labels)
            .with_default(&checked)
            .with_page_size(PAGE_SIZE)
            .with_vim_mode(true)
            .with_help_message(MULTI_HELP)
            .prompt(),
    )?
    else {
        return Ok(None);
    };
    for name in &programs {
        let enabled = chosen.iter().any(|label| label == &format!("{name}.group"));
        set_path(target, &["programs", "linux", name, "group"], Value::Bool(enabled));
    }
    Ok(Some(()))
}

fn prompt_and_set_list(label: &str, defaults: &Value, target: &mut Value, path: &[&str]) -> Result<Option<()>> {
    let mut options = string_list(defaults, path);
    let current = string_list(target, path);
    for item in &current {
        if !options.contains(item) {
            options.push(item.clone());
        }
    }
    if options.is_empty() {
        return Ok(Some(()));
    }
    let checked: Vec<usize> =
        options.iter().enumerate().filter(|(_, item)| current.contains(item)).map(|(i, _)| i).collect();
    let Some(picked) = prompt_or_cancel(
        MultiSelect::new(label, options)
            .with_default(&checked)
            .with_page_size(PAGE_SIZE)
            .with_vim_mode(true)
            .with_help_message(MULTI_HELP)
            .prompt(),
    )?
    else {
        return Ok(None);
    };
    set_string_list(target, path, picked);
    Ok(Some(()))
}

fn prompt_or_cancel<T>(result: inquire::error::InquireResult<T>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(InquireError::OperationCanceled | InquireError::OperationInterrupted) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// Compute minimal overlay against `defaults`, validate via `Config::from_layers`, & render YAML
fn render_diff(defaults: &Value, target: &Value) -> Result<String> {
    let diff = diff_value(defaults, target);
    Config::from_layers(diff.clone().unwrap_or(Value::Null)).context("validate generated config")?;
    match diff {
        Some(value) => Ok(yaml_serde::to_string(&value)?),
        None => Ok("# using cozydot defaults\n".into()),
    }
}

// recursive inverse of `config::merge`: omit equal subtrees, emit `null` for removed keys
fn diff_value(base: &Value, target: &Value) -> Option<Value> {
    if base == target {
        return None;
    }
    match (base, target) {
        (Value::Mapping(base_map), Value::Mapping(target_map)) => {
            let mut diff = Mapping::new();
            for (key, base_val) in base_map {
                match target_map.get(key) {
                    Some(target_val) => {
                        if let Some(child) = diff_value(base_val, target_val) {
                            diff.insert(key.clone(), child);
                        }
                    }
                    None => {
                        diff.insert(key.clone(), Value::Null);
                    }
                }
            }
            for (key, target_val) in target_map {
                if !base_map.contains_key(key) {
                    diff.insert(key.clone(), target_val.clone());
                }
            }
            if diff.is_empty() { None } else { Some(Value::Mapping(diff)) }
        }
        _ => Some(target.clone()),
    }
}

fn stage_enabled(target: &Value, name: &str) -> bool {
    match target.get(name) {
        None | Some(Value::Null) => false,
        Some(Value::Sequence(items)) => !items.is_empty(),
        Some(_) => true,
    }
}

fn repo_name(value: &Value) -> Option<String> {
    value.get("name").and_then(Value::as_str).map(str::to_owned)
}

fn get_path<'a>(root: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(root, |node, key| node.get(*key))
}

fn set_path(root: &mut Value, path: &[&str], value: Value) {
    let Some((last, parents)) = path.split_last() else { return };
    let mut node = root;
    for key in parents {
        if !node.is_mapping() {
            *node = Value::Mapping(Mapping::new());
        }
        let map = node.as_mapping_mut().expect("mapping created above");
        node = map.entry(Value::from(*key)).or_insert_with(|| Value::Mapping(Mapping::new()));
    }
    if !node.is_mapping() {
        *node = Value::Mapping(Mapping::new());
    }
    node.as_mapping_mut().expect("mapping created above").insert(Value::from(*last), value);
}

fn remove_key(root: &mut Value, path: &[&str]) {
    let Some((last, parents)) = path.split_last() else { return };
    let mut node = root;
    for key in parents {
        let Some(next) = node.as_mapping_mut().and_then(|map| map.get_mut(*key)) else { return };
        node = next;
    }
    if let Some(map) = node.as_mapping_mut() {
        map.remove(*last);
    }
}

fn string_list(root: &Value, path: &[&str]) -> Vec<String> {
    get_path(root, path)
        .and_then(Value::as_sequence)
        .map(|seq| seq.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default()
}

fn set_string_list(root: &mut Value, path: &[&str], items: Vec<String>) {
    set_path(root, path, Value::Sequence(items.into_iter().map(Value::String).collect()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untouched_defaults_emit_comment_only_file() {
        let defaults = config::parse_yaml(config::DEFAULTS).unwrap();
        let yaml = render_diff(&defaults, &defaults).unwrap();
        assert_eq!(yaml, "# using cozydot defaults\n");
        let parsed = config::parse_yaml(&yaml).unwrap();
        assert!(parsed.is_null());
    }

    #[test]
    fn disabled_stage_and_filtered_list_write_minimal_diff() {
        let defaults = config::parse_yaml(config::DEFAULTS).unwrap();
        let mut target = defaults.clone();
        remove_key(&mut target, &["desktop"]);
        let mut skills = string_list(&target, &["skills"]);
        skills.pop();
        set_string_list(&mut target, &["skills"], skills.clone());

        let yaml = render_diff(&defaults, &target).unwrap();
        let overlay = config::parse_yaml(&yaml).unwrap();
        assert_eq!(overlay.get("desktop"), Some(&Value::Null));
        assert!(overlay.get("packages").is_none());
        let merged = config::merged(overlay).unwrap();
        assert_eq!(merged, target);
        assert_eq!(string_list(&merged, &["skills"]), skills);
    }

    #[test]
    fn opting_in_docker_group_writes_only_that_boolean() {
        let defaults = config::parse_yaml(config::DEFAULTS).unwrap();
        let mut target = defaults.clone();
        set_path(&mut target, &["programs", "linux", "docker", "group"], Value::Bool(true));

        let yaml = render_diff(&defaults, &target).unwrap();
        assert_eq!(yaml, "programs:\n  linux:\n    docker:\n      group: true\n");
    }
}
