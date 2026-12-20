//! Read & patch keys in config.yaml

use crate::{
    bundle,
    config::{self, Config},
    paths,
};
use anyhow::{Context, Result, bail, ensure};
use std::path::Path;
use yaml_serde::{Mapping, Value};
use yamlpatch::{Op, Patch};
use yamlpath::{Document, Route};

/// Current config as YAML / the value at `key`
pub(crate) fn get(key: Option<&str>) -> Result<String> {
    let path = paths::config_path()?;
    let merged = config::merged(config::read_user(&path)?)?;
    Config::from_value(&merged).with_context(|| format!("validate {}", path.display()))?;
    let Some(key) = key else { return Ok(yaml_serde::to_string(&merged)?) };
    let mut value = &merged;
    for part in key.split('.') {
        let unknown = || format!("unknown key `{key}`, run `cozydot config get` to list keys");
        value = value.get(part).with_context(unknown)?;
    }
    Ok(yaml_serde::to_string(value)?)
}

/// Set `key` to `value` parsed as YAML, keeping the file's comments & formatting
pub(crate) fn set(key: &str, value: &str) -> Result<()> {
    let keys: Vec<&str> = key.split('.').collect();
    if keys.iter().any(|part| part.is_empty()) {
        bail!("invalid key `{key}`, expected a key such as `dotfiles.replace`");
    }
    let value: Value = yaml_serde::from_str(value).with_context(|| format!("parse value for `{key}`"))?;
    let path = paths::config_path()?;
    let text = config::read_user_text(&path)?;
    let parsed = text.as_deref().map(yaml_serde::from_str::<Value>).transpose();
    let user = parsed.with_context(|| format!("parse {}", path.display()))?;
    let patched = match (text, user) {
        (Some(text), Some(user)) if !user.is_null() => {
            ensure!(user.is_mapping(), "{}: expected a mapping at the top level", path.display());
            // the deepest existing mapping on the key path decides between replace & add
            let mut depth = 0;
            let mut node = &user;
            while let Some(child) = keys.get(depth).and_then(|part| node.as_mapping()?.get(*part)) {
                node = child;
                depth += 1;
            }
            let (route, operation) = if depth == keys.len() {
                (&keys[..], Op::Replace(value))
            } else if depth > 0 && !node.is_mapping() {
                (&keys[..depth], Op::Replace(nested(&keys[depth..], value)))
            } else {
                let added = nested(&keys[depth + 1..], value);
                (&keys[..depth], Op::Add { key: keys[depth].to_owned(), value: added })
            };
            let route = Route::from(route.iter().map(|&part| part.into()).collect::<Vec<_>>());
            let document = Document::new(text).with_context(|| format!("parse {}", path.display()))?;
            let patch = Patch { route, operation };
            let patched = yamlpatch::apply_yaml_patches(&document, &[patch]);
            patched.with_context(|| format!("patch `{key}` in {}", path.display()))?.source().to_owned()
        }
        // an empty / comment-only file keeps its comments above the new key
        (text, _) => {
            let mut text = text.unwrap_or_default();
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text + &yaml_serde::to_string(&nested(&keys, value))?
        }
    };
    let user: Value = yaml_serde::from_str(&patched).with_context(|| format!("parse patched {}", path.display()))?;
    Config::from_layers(user).with_context(|| format!("set `{key}` failed, {} is unchanged", path.display()))?;
    bundle::write_file(&paths::config_dir()?, Path::new("config.yaml"), patched.as_bytes(), 0o644)
}

// build a nested YAML block for a missing key path, eg `[a, b]` -> `{a: {b: value}}`
fn nested(keys: &[&str], mut value: Value) -> Value {
    for &key in keys.iter().rev() {
        let mut map = Mapping::new();
        map.insert(Value::from(key), value);
        value = Value::Mapping(map);
    }
    value
}
