//! Interactive tree-navigator wizard driven by configs/config.yaml & presets

use std::{
    fmt, fs,
    io::{self, IsTerminal},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use inquire::{Confirm, InquireError, MultiSelect, Select, Text};
use yaml_serde::{Mapping, Value};

use crate::{
    bundle::{self, Preset},
    config::{self, Config},
    paths,
    style::{ERROR, STATUS},
};

const PAGE_SIZE: usize = 12;
const ROOT_HELP: &str = "↑/↓ or j/k to move, Enter to open/toggle, Ctrl-C to cancel";
const SUBMENU_HELP: &str = "↑/↓ or j/k to move, Enter to open/toggle, Esc to go back, Ctrl-C to cancel";
const MULTI_HELP: &str = "↑/↓ or j/k to move, Space to toggle, Enter to confirm, Esc to go back";
const TEXT_HELP: &str = "Enter to save, leave blank to unset, Esc to go back";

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

    fn name(self) -> String {
        match self {
            Self::Default => "default".into(),
            Self::Preset(preset) => preset.to_possible_value().map_or_else(String::new, |v| v.get_name().to_owned()),
        }
    }

    fn source(self) -> &'static str {
        match self {
            Self::Default => config::DEFAULTS,
            Self::Preset(preset) => preset.yaml(),
        }
    }

    fn overlay(self) -> Result<Value> {
        match self {
            Self::Default => Ok(Value::Null),
            Self::Preset(preset) => yaml_serde::from_str(preset.yaml()).context("parse bundled preset"),
        }
    }
}

impl fmt::Display for Profile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = self.name();
        let desc = self.source().lines().next().and_then(|line| line.trim().strip_prefix('#')).map(str::trim);
        match desc.filter(|text| !text.is_empty()) {
            Some(desc) => write!(f, "{name} - {desc}"),
            None => f.write_str(&name),
        }
    }
}

enum PromptOutcome<T> {
    Value(T),
    Back,
    Cancel,
}

enum NavAction<'a> {
    Branch { label: String, path: Vec<&'a str>, node: &'a Value },
    Sequence { label: String, path: Vec<&'a str>, items: &'a [Value] },
    NamedMap { label: String, path: Vec<&'a str>, items: &'a Mapping },
    Bool { label: String, path: Vec<&'a str>, current: bool },
    String { label: String, path: Vec<&'a str>, current: Option<String> },
    Back,
    Done,
}

impl fmt::Display for NavAction<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Branch { label, .. } => write!(f, "{label}/"),
            Self::Sequence { label, .. } | Self::NamedMap { label, .. } => f.write_str(label),
            Self::Bool { label, current, .. } => write!(f, "{label}: {current}"),
            Self::String { label, current, .. } => match current {
                Some(val) => write!(f, "{label}: {val}"),
                None => write!(f, "{label}: null"),
            },
            Self::Back => f.write_str("← Back"),
            Self::Done => f.write_str("Done (preview & write)"),
        }
    }
}

/// Interactively create `~/.config/cozydot/config.yaml` with only differences from defaults
/// Returns `Ok(None)` when the user cancels without writing
pub(crate) fn create() -> Result<Option<PathBuf>> {
    let root = paths::config_dir()?;
    let path = root.join("config.yaml");
    ensure!(fs::symlink_metadata(&path).is_err(), "{} already exists, remove it first", path.display());
    let interactive = io::stdin().is_terminal() && io::stdout().is_terminal();
    let non_tty = "config create requires an interactive terminal, use `cozydot config use <preset>` or `cozydot config set` instead";
    ensure!(interactive, non_tty);

    let defaults: Value = yaml_serde::from_str(config::DEFAULTS).context("parse bundled defaults")?;

    let select = Select::new("preset:", Profile::all()).with_vim_mode(true).with_help_message(ROOT_HELP);
    let PromptOutcome::Value(profile) = prompt_outcome(select.prompt())? else { return Ok(None) };
    let mut target = config::merged(profile.overlay()?)?;

    loop {
        if !navigate_menu(&defaults, &mut target)? {
            return Ok(None);
        }
        let yaml = match render_diff(&defaults, &target) {
            Ok(yaml) => yaml,
            Err(error) => {
                anstream::eprintln!("{ERROR}Invalid config: {error:#}{ERROR:#}\n");
                continue;
            }
        };
        anstream::println!("\n{STATUS}Preview ({}){STATUS:#}\n{yaml}", path.display());
        let prompt = format!("Write {}?", path.display());
        let confirm = Confirm::new(&prompt).with_default(true);
        let PromptOutcome::Value(true) = prompt_outcome(confirm.prompt())? else { return Ok(None) };
        bundle::write_file(&root, Path::new("config.yaml"), yaml.as_bytes(), 0o644)?;
        return Ok(Some(path));
    }
}

// returns `Ok(true)` to continue/finish, `Ok(false)` when the user cancelled with Ctrl-C (or Esc at root)
fn navigate_menu(defaults_node: &Value, target: &mut Value) -> Result<bool> {
    let Some(root_map) = defaults_node.as_mapping() else { return Ok(true) };
    let mut stack = vec![(Vec::new(), root_map, 0)];

    while let Some((prefix, map, cursor)) = stack.last_mut() {
        let at_root = prefix.is_empty();
        let title = if at_root { "config:".to_owned() } else { format!("{}:", prefix.join(".")) };
        let help = if at_root { ROOT_HELP } else { SUBMENU_HELP };
        let mut items = build_menu_entries(prefix, map, target);
        items.push(if at_root { NavAction::Done } else { NavAction::Back });
        let start = (*cursor).min(items.len().saturating_sub(1));

        let select = Select::new(&title, items).with_starting_cursor(start).with_page_size(PAGE_SIZE);
        let select = select.with_vim_mode(true).with_help_message(help);

        match prompt_outcome(select.raw_prompt())? {
            PromptOutcome::Cancel => return Ok(false),
            PromptOutcome::Back if at_root => return Ok(false),
            PromptOutcome::Back => {
                stack.pop();
            }
            PromptOutcome::Value(choice) => {
                *cursor = choice.index;
                match choice.value {
                    NavAction::Back | NavAction::Done => {
                        stack.pop();
                    }
                    NavAction::Branch { path, node, .. } => {
                        if let Some(child_map) = node.as_mapping() {
                            stack.push((path, child_map, 0));
                        }
                    }
                    NavAction::Sequence { path, items, .. } => {
                        let label = format!("{}:", path.join("."));
                        let outcome = if items.iter().any(|item| entry_name(item).is_some()) {
                            prompt_named_entries(&label, items, target, &path)?
                        } else {
                            prompt_list(&label, items, target, &path)?
                        };
                        if matches!(outcome, PromptOutcome::Cancel) {
                            return Ok(false);
                        }
                    }
                    NavAction::NamedMap { path, items, .. } => {
                        let label = format!("{}:", path.join("."));
                        if matches!(prompt_named_map(&label, items, target, &path)?, PromptOutcome::Cancel) {
                            return Ok(false);
                        }
                    }
                    NavAction::Bool { path, current, .. } => {
                        set_path(target, &path, Value::Bool(!current));
                    }
                    NavAction::String { path, current, .. } => {
                        let label = format!("{}:", path.join("."));
                        if matches!(prompt_string(&label, current.as_deref(), target, &path)?, PromptOutcome::Cancel) {
                            return Ok(false);
                        }
                    }
                }
            }
        }
    }
    Ok(true)
}

fn build_menu_entries<'a>(prefix: &[&'a str], map: &'a Mapping, target: &Value) -> Vec<NavAction<'a>> {
    let mut entries = Vec::new();
    for (key, value) in host_children(map) {
        let mut path = prefix.to_vec();
        path.push(key);
        if let Some(entry) = collapse_entry(key, path, value, target) {
            entries.push(entry);
        }
    }
    entries
}

// collapse single-child branches (eg `fonts` -> `fonts.nerd`, `flatpak` -> `flatpak.apps`) so users skip 1-item menus
fn collapse_entry<'a>(
    first_key: &'a str,
    mut path: Vec<&'a str>,
    mut node: &'a Value,
    target: &Value,
) -> Option<NavAction<'a>> {
    let mut label = first_key.to_owned();
    loop {
        match node {
            Value::Sequence(items) => return Some(NavAction::Sequence { label, path, items }),
            Value::Bool(_) => {
                let current = get_path(target, &path).and_then(Value::as_bool).unwrap_or(false);
                return Some(NavAction::Bool { label, path, current });
            }
            Value::String(_) => {
                let current = get_path(target, &path).and_then(Value::as_str).map(str::to_owned);
                return Some(NavAction::String { label, path, current });
            }
            Value::Mapping(map) => {
                if path == ["packages", "linux", "apt", "repos"] {
                    return Some(NavAction::NamedMap { label, path, items: map });
                }
                let children = host_children(map);
                if children.is_empty() {
                    return None;
                }
                if children.len() == 1 {
                    let (child_key, child_val) = children[0];
                    label.push('.');
                    label.push_str(child_key);
                    path.push(child_key);
                    node = child_val;
                    continue;
                }
                return Some(NavAction::Branch { label, path, node });
            }
            _ => return None,
        }
    }
}

fn host_children(map: &Mapping) -> Vec<(&str, &Value)> {
    let other_os = if cfg!(target_os = "macos") { "linux" } else { "macos" };
    let mut out = Vec::new();
    for (key, value) in map {
        let Some(key_str) = key.as_str() else { continue };
        if key_str != other_os {
            out.push((key_str, value));
        }
    }
    out
}

fn prompt_named_map(
    label: &str,
    default_items: &Mapping,
    target: &mut Value,
    path: &[&str],
) -> Result<PromptOutcome<()>> {
    let mut pool = default_items.clone();
    let current = get_path(target, path).and_then(Value::as_mapping).cloned().unwrap_or_default();
    for (key, value) in &current {
        pool.entry(key.clone()).or_insert_with(|| value.clone());
    }
    let mut names = Vec::new();
    let mut checked = Vec::new();
    for key in pool.keys() {
        let Some(name) = key.as_str() else { continue };
        if current.contains_key(key) {
            checked.push(names.len());
        }
        names.push(name.to_owned());
    }
    if names.is_empty() {
        return Ok(PromptOutcome::Value(()));
    }
    let chosen = match prompt_multi(label, names, &checked)? {
        PromptOutcome::Value(values) => values,
        PromptOutcome::Back => return Ok(PromptOutcome::Back),
        PromptOutcome::Cancel => return Ok(PromptOutcome::Cancel),
    };
    pool.retain(|key, _| key.as_str().is_some_and(|name| chosen.iter().any(|picked| picked == name)));
    set_path(target, path, Value::Mapping(pool));
    Ok(PromptOutcome::Value(()))
}

fn prompt_named_entries(
    label: &str,
    default_items: &[Value],
    target: &mut Value,
    path: &[&str],
) -> Result<PromptOutcome<()>> {
    let mut pool = default_items.to_vec();
    let current = get_path(target, path).and_then(Value::as_sequence).cloned().unwrap_or_default();
    for entry in &current {
        let Some(name) = entry_name(entry) else { continue };
        if !pool.iter().any(|item| entry_name(item).as_deref() == Some(name.as_str())) {
            pool.push(entry.clone());
        }
    }
    let mut names = Vec::new();
    let mut checked = Vec::new();
    for entry in &pool {
        let Some(name) = entry_name(entry) else { continue };
        if current.iter().any(|item| entry_name(item).as_deref() == Some(name.as_str())) {
            checked.push(names.len());
        }
        names.push(name);
    }
    if names.is_empty() {
        return Ok(PromptOutcome::Value(()));
    }
    let chosen = match prompt_multi(label, names, &checked)? {
        PromptOutcome::Value(values) => values,
        PromptOutcome::Back => return Ok(PromptOutcome::Back),
        PromptOutcome::Cancel => return Ok(PromptOutcome::Cancel),
    };
    pool.retain(|entry| entry_name(entry).is_some_and(|name| chosen.contains(&name)));
    set_path(target, path, Value::Sequence(pool));
    Ok(PromptOutcome::Value(()))
}

fn prompt_list(label: &str, default_items: &[Value], target: &mut Value, path: &[&str]) -> Result<PromptOutcome<()>> {
    let mut options = Vec::new();
    for value in default_items {
        let Some(text) = value.as_str() else { continue };
        if !options.iter().any(|existing| existing == text) {
            options.push(text.to_owned());
        }
    }
    let current = string_list(target, path);
    for item in &current {
        if !options.contains(item) {
            options.push(item.clone());
        }
    }
    if options.is_empty() {
        return Ok(PromptOutcome::Value(()));
    }
    let mut checked = Vec::new();
    for (index, item) in options.iter().enumerate() {
        if current.contains(item) {
            checked.push(index);
        }
    }
    let picked = match prompt_multi(label, options, &checked)? {
        PromptOutcome::Value(values) => values,
        PromptOutcome::Back => return Ok(PromptOutcome::Back),
        PromptOutcome::Cancel => return Ok(PromptOutcome::Cancel),
    };
    set_path(target, path, Value::Sequence(picked.into_iter().map(Value::String).collect()));
    Ok(PromptOutcome::Value(()))
}

fn prompt_string(label: &str, current: Option<&str>, target: &mut Value, path: &[&str]) -> Result<PromptOutcome<()>> {
    let prompt = Text::new(label).with_initial_value(current.unwrap_or("")).with_help_message(TEXT_HELP);
    let value = match prompt_outcome(prompt.prompt())? {
        PromptOutcome::Value(text) => text,
        PromptOutcome::Back => return Ok(PromptOutcome::Back),
        PromptOutcome::Cancel => return Ok(PromptOutcome::Cancel),
    };
    let trimmed = value.trim();
    if trimmed.is_empty() {
        remove_key(target, path);
    } else {
        set_path(target, path, Value::String(trimmed.to_owned()));
    }
    Ok(PromptOutcome::Value(()))
}

fn prompt_multi(label: &str, options: Vec<String>, checked: &[usize]) -> Result<PromptOutcome<Vec<String>>> {
    let prompt = MultiSelect::new(label, options).with_default(checked).with_page_size(PAGE_SIZE);
    let prompt = prompt.with_vim_mode(true).with_help_message(MULTI_HELP);
    prompt_outcome(prompt.prompt())
}

fn prompt_outcome<T>(result: inquire::error::InquireResult<T>) -> Result<PromptOutcome<T>> {
    match result {
        Ok(value) => Ok(PromptOutcome::Value(value)),
        Err(InquireError::OperationCanceled) => Ok(PromptOutcome::Back),
        Err(InquireError::OperationInterrupted) => Ok(PromptOutcome::Cancel),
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

fn entry_name(value: &Value) -> Option<String> {
    value.get("name").and_then(Value::as_str).map(str::to_owned)
}

fn get_path<'a>(root: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut node = root;
    for key in path {
        node = node.get(*key)?;
    }
    Some(node)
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
    let Some(seq) = get_path(root, path).and_then(Value::as_sequence) else { return Vec::new() };
    let mut items = Vec::new();
    for value in seq {
        if let Some(text) = value.as_str() {
            items.push(text.to_owned());
        }
    }
    items
}
