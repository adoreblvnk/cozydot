//! Interactive wizard that filters bundled defaults into a minimal config.yaml

use crate::{
    bundle::{self, Preset},
    config::{self, Config},
    paths,
    stage::Stage,
};
use anyhow::{Context, Result, bail};
use inquire::{MultiSelect, Select};
use std::{
    fmt, fs,
    path::{Path, PathBuf},
};
use yaml_serde::{Mapping, Value};

const STAGES: [Stage; 8] = [
    Stage::System,
    Stage::Packages,
    Stage::Tools,
    Stage::Fonts,
    Stage::Dotfiles,
    Stage::Skills,
    Stage::Programs,
    Stage::Desktop,
];

const AGENT_OMP: &str = "can1357/tap/omp";
const AGENT_OPENCODE: &str = "opencode";
const AGENT_CLAUDE: &str = "@anthropic-ai/claude-code";
const AGENT_CODEX: &str = "@openai/codex";

#[derive(Clone, Copy)]
enum Profile {
    Default,
    Cli,
    Vm,
}

impl Profile {
    fn overlay(self) -> Result<Value> {
        match self {
            Self::Default => Ok(Value::Null),
            Self::Cli => config::parse_yaml(Preset::Cli.yaml()).context("parse cli preset"),
            Self::Vm => config::parse_yaml(Preset::Vm.yaml()).context("parse vm preset"),
        }
    }
}

impl fmt::Display for Profile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Default => f.write_str("Default workstation"),
            Self::Cli => f.write_str("CLI / WSL"),
            Self::Vm => f.write_str("VM"),
        }
    }
}

/// Interactively create `~/.config/cozydot/config.yaml` with only differences from defaults
pub(crate) fn create() -> Result<PathBuf> {
    let root = paths::config_dir()?;
    let path = root.join("config.yaml");
    if fs::symlink_metadata(&path).is_ok() {
        bail!("{} already exists, remove it first", path.display());
    }

    let defaults = config::parse_yaml(config::DEFAULTS).context("parse bundled defaults")?;
    let profile =
        Select::new("Base profile:", vec![Profile::Default, Profile::Cli, Profile::Vm]).with_vim_mode(true).prompt()?;
    let mut target = config::merged(profile.overlay()?)?;

    let stage_names: Vec<&str> = STAGES.iter().map(|stage| stage.name()).collect();
    let default_stages: Vec<usize> = stage_names
        .iter()
        .enumerate()
        .filter(|(_, name)| stage_enabled(&target, name))
        .map(|(index, _)| index)
        .collect();
    let chosen_stages =
        MultiSelect::new("Stages:", stage_names.clone()).with_default(&default_stages).with_vim_mode(true).prompt()?;

    for name in &stage_names {
        if !chosen_stages.contains(name) {
            remove_key(&mut target, &[name]);
        }
    }

    if chosen_stages.contains(&"packages") {
        prompt_packages(&defaults, &mut target)?;
    }
    if chosen_stages.contains(&"tools") {
        prompt_tools(&defaults, &mut target)?;
    }
    if chosen_stages.contains(&"packages") || chosen_stages.contains(&"tools") {
        prompt_coding_agents(
            &defaults,
            &mut target,
            chosen_stages.contains(&"packages"),
            chosen_stages.contains(&"tools"),
        )?;
    }
    if chosen_stages.contains(&"fonts") {
        let picked = prompt_string_list("Nerd Fonts:", &defaults, &target, &["fonts", "nerd"], &[])?;
        set_string_list(&mut target, &["fonts", "nerd"], picked);
    }
    if chosen_stages.contains(&"dotfiles") {
        let all = prompt_string_list("Dotfiles (all platforms):", &defaults, &target, &["dotfiles", "all"], &[])?;
        set_string_list(&mut target, &["dotfiles", "all"], all);
        let os_key = if cfg!(target_os = "macos") { "macos" } else { "linux" };
        let os_label = if cfg!(target_os = "macos") { "Dotfiles (macOS):" } else { "Dotfiles (Linux):" };
        let os_dots = prompt_string_list(os_label, &defaults, &target, &["dotfiles", os_key], &[])?;
        set_string_list(&mut target, &["dotfiles", os_key], os_dots);
    }
    if chosen_stages.contains(&"skills") {
        let skills = prompt_string_list("Agent skills:", &defaults, &target, &["skills"], &[])?;
        set_string_list(&mut target, &["skills"], skills);
    }
    if chosen_stages.contains(&"programs") && !cfg!(target_os = "macos") {
        prompt_linux_programs(&mut target)?;
    }

    let yaml = render_diff(&defaults, &target)?;
    bundle::write_file(&root, Path::new("config.yaml"), yaml.as_bytes(), 0o644)?;
    Ok(path)
}

fn prompt_packages(defaults: &Value, target: &mut Value) -> Result<()> {
    let agent_formulae = [AGENT_OMP, AGENT_OPENCODE];
    let formulae = prompt_string_list(
        "Homebrew formulae:",
        defaults,
        target,
        &["packages", "homebrew", "formulae"],
        &agent_formulae,
    )?;
    // preserve any pre-existing agent formulae until the coding-agents prompt runs
    let mut kept_agents: Vec<String> = string_list(target, &["packages", "homebrew", "formulae"])
        .into_iter()
        .filter(|item| agent_formulae.contains(&item.as_str()))
        .collect();
    kept_agents.extend(formulae);
    let ordered = order_like_defaults(&string_list(defaults, &["packages", "homebrew", "formulae"]), kept_agents);
    set_string_list(target, &["packages", "homebrew", "formulae"], ordered);

    let casks = prompt_string_list("Homebrew casks:", defaults, target, &["packages", "homebrew", "casks"], &[])?;
    set_string_list(target, &["packages", "homebrew", "casks"], casks);

    if cfg!(target_os = "macos") {
        let mac_formulae = prompt_string_list(
            "macOS Homebrew formulae:",
            defaults,
            target,
            &["packages", "macos", "homebrew", "formulae"],
            &[],
        )?;
        set_string_list(target, &["packages", "macos", "homebrew", "formulae"], mac_formulae);
        let mac_casks = prompt_string_list(
            "macOS Homebrew casks:",
            defaults,
            target,
            &["packages", "macos", "homebrew", "casks"],
            &[],
        )?;
        set_string_list(target, &["packages", "macos", "homebrew", "casks"], mac_casks);
    } else {
        let apt = prompt_string_list("APT packages:", defaults, target, &["packages", "linux", "apt", "install"], &[])?;
        set_string_list(target, &["packages", "linux", "apt", "install"], apt);

        prompt_apt_repos(defaults, target)?;

        let flatpak =
            prompt_string_list("Flatpak apps:", defaults, target, &["packages", "linux", "flatpak", "apps"], &[])?;
        set_string_list(target, &["packages", "linux", "flatpak", "apps"], flatpak);
    }
    Ok(())
}

fn prompt_apt_repos(defaults: &Value, target: &mut Value) -> Result<()> {
    let path = &["packages", "linux", "apt", "repos"];
    let default_repos = get_path(defaults, path).and_then(Value::as_sequence).cloned().unwrap_or_default();
    let current_repos = get_path(target, path).and_then(Value::as_sequence).cloned().unwrap_or_default();
    let names: Vec<String> = default_repos.iter().filter_map(repo_name).collect();
    let current_names: Vec<String> = current_repos.iter().filter_map(repo_name).collect();
    let checked: Vec<usize> =
        names.iter().enumerate().filter(|(_, name)| current_names.contains(name)).map(|(i, _)| i).collect();
    let chosen = MultiSelect::new("APT repositories:", names).with_default(&checked).with_vim_mode(true).prompt()?;
    let selected: Vec<Value> =
        default_repos.into_iter().filter(|repo| repo_name(repo).is_some_and(|name| chosen.contains(&name))).collect();
    set_path(target, path, Value::Sequence(selected));
    Ok(())
}

fn prompt_tools(defaults: &Value, target: &mut Value) -> Result<()> {
    let runtimes = ["rust", "node", "python", "go"];
    let checked: Vec<usize> = runtimes
        .iter()
        .enumerate()
        .filter(|(_, key)| get_path(target, &["tools", key]).is_some_and(|value| !value.is_null()))
        .map(|(i, _)| i)
        .collect();
    let chosen =
        MultiSelect::new("Toolchains:", runtimes.to_vec()).with_default(&checked).with_vim_mode(true).prompt()?;
    for key in runtimes {
        if !chosen.contains(&key) {
            remove_key(target, &["tools", key]);
        } else if get_path(target, &["tools", key]).is_none()
            && let Some(default_val) = get_path(defaults, &["tools", key]).cloned()
        {
            set_path(target, &["tools", key], default_val);
        }
    }
    if chosen.contains(&"node") {
        let agent_npm = [AGENT_CLAUDE, AGENT_CODEX];
        let npm = prompt_string_list("Global npm packages:", defaults, target, &["tools", "npm"], &agent_npm)?;
        set_string_list(target, &["tools", "npm"], npm);
    } else {
        set_string_list(target, &["tools", "npm"], Vec::new());
    }
    Ok(())
}

fn prompt_coding_agents(defaults: &Value, target: &mut Value, has_packages: bool, has_tools: bool) -> Result<()> {
    let mut options = Vec::new();
    if has_packages {
        options.extend(["omp", "opencode"]);
    }
    if has_tools {
        options.extend(["claude-code", "codex"]);
    }
    let current_formulae = string_list(target, &["packages", "homebrew", "formulae"]);
    let current_npm = string_list(target, &["tools", "npm"]);
    let checked: Vec<usize> = options
        .iter()
        .enumerate()
        .filter(|(_, agent)| match **agent {
            "omp" => current_formulae.iter().any(|item| item == AGENT_OMP),
            "opencode" => current_formulae.iter().any(|item| item == AGENT_OPENCODE),
            "claude-code" => current_npm.iter().any(|item| item == AGENT_CLAUDE),
            "codex" => current_npm.iter().any(|item| item == AGENT_CODEX),
            _ => false,
        })
        .map(|(i, _)| i)
        .collect();
    let chosen = MultiSelect::new("Coding agents:", options).with_default(&checked).with_vim_mode(true).prompt()?;
    apply_coding_agents(defaults, target, &chosen, has_packages, has_tools);
    Ok(())
}

fn apply_coding_agents(defaults: &Value, target: &mut Value, chosen: &[&str], has_packages: bool, has_tools: bool) {
    if has_packages {
        let mut formulae: Vec<String> = string_list(target, &["packages", "homebrew", "formulae"])
            .into_iter()
            .filter(|item| item != AGENT_OMP && item != AGENT_OPENCODE)
            .collect();
        if chosen.contains(&"omp") {
            formulae.push(AGENT_OMP.into());
        }
        if chosen.contains(&"opencode") {
            formulae.push(AGENT_OPENCODE.into());
        }
        let ordered = order_like_defaults(&string_list(defaults, &["packages", "homebrew", "formulae"]), formulae);
        set_string_list(target, &["packages", "homebrew", "formulae"], ordered);
    }
    if has_tools {
        let mut npm: Vec<String> = string_list(target, &["tools", "npm"])
            .into_iter()
            .filter(|item| item != AGENT_CLAUDE && item != AGENT_CODEX)
            .collect();
        if chosen.contains(&"claude-code") {
            npm.push(AGENT_CLAUDE.into());
        }
        if chosen.contains(&"codex") {
            npm.push(AGENT_CODEX.into());
        }
        if !npm.is_empty()
            && get_path(target, &["tools", "node"]).is_none()
            && let Some(node) = get_path(defaults, &["tools", "node"]).cloned()
        {
            set_path(target, &["tools", "node"], node);
        }
        let ordered = order_like_defaults(&string_list(defaults, &["tools", "npm"]), npm);
        set_string_list(target, &["tools", "npm"], ordered);
    }
}

fn prompt_linux_programs(target: &mut Value) -> Result<()> {
    let options = ["docker.group", "libvirt.group"];
    let checked: Vec<usize> = options
        .iter()
        .enumerate()
        .filter(|(_, key)| {
            let group = key.split('.').next().unwrap_or_default();
            get_path(target, &["programs", "linux", group, "group"]).and_then(Value::as_bool).unwrap_or(false)
        })
        .map(|(i, _)| i)
        .collect();
    let chosen = MultiSelect::new("Linux privileged groups (opt-in):", options.to_vec())
        .with_default(&checked)
        .with_vim_mode(true)
        .prompt()?;
    set_path(target, &["programs", "linux", "docker", "group"], Value::Bool(chosen.contains(&"docker.group")));
    set_path(target, &["programs", "linux", "libvirt", "group"], Value::Bool(chosen.contains(&"libvirt.group")));
    Ok(())
}

fn prompt_string_list(
    label: &str,
    defaults: &Value,
    target: &Value,
    path: &[&str],
    exclude: &[&str],
) -> Result<Vec<String>> {
    let mut options: Vec<String> =
        string_list(defaults, path).into_iter().filter(|item| !exclude.contains(&item.as_str())).collect();
    let current = string_list(target, path);
    for item in &current {
        if !exclude.contains(&item.as_str()) && !options.contains(item) {
            options.push(item.clone());
        }
    }
    let checked: Vec<usize> =
        options.iter().enumerate().filter(|(_, item)| current.contains(item)).map(|(i, _)| i).collect();
    Ok(MultiSelect::new(label, options).with_default(&checked).with_vim_mode(true).prompt()?)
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

fn order_like_defaults(defaults: &[String], mut items: Vec<String>) -> Vec<String> {
    let mut ordered = Vec::with_capacity(items.len());
    for item in defaults {
        if let Some(pos) = items.iter().position(|candidate| candidate == item) {
            ordered.push(items.remove(pos));
        }
    }
    ordered.extend(items);
    ordered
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
    fn coding_agents_add_expected_packages_and_enable_node() {
        let defaults = config::parse_yaml(config::DEFAULTS).unwrap();
        let mut target = defaults.clone();
        remove_key(&mut target, &["tools", "node"]);
        set_string_list(&mut target, &["tools", "npm"], Vec::new());

        apply_coding_agents(&defaults, &mut target, &["omp", "claude-code", "opencode", "codex"], true, true);
        let yaml = render_diff(&defaults, &target).unwrap();
        let overlay = config::parse_yaml(&yaml).unwrap();
        let merged = config::merged(overlay).unwrap();
        let formulae = string_list(&merged, &["packages", "homebrew", "formulae"]);
        let npm = string_list(&merged, &["tools", "npm"]);
        assert!(formulae.contains(&AGENT_OMP.to_owned()));
        assert!(formulae.contains(&AGENT_OPENCODE.to_owned()));
        assert!(npm.contains(&AGENT_CLAUDE.to_owned()));
        assert!(npm.contains(&AGENT_CODEX.to_owned()));
        assert!(get_path(&merged, &["tools", "node"]).is_some());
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
