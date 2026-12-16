#[allow(dead_code)]
mod util;

use std::fs;

use predicates::prelude::*;
use util::TestEnv;

// get reads the defaults, then config.yaml merged over them: lists replace & null removes
#[test]
fn config_get_reads_merged_config() {
    let env = TestEnv::new();
    env.cozydot().args(["config", "get", "dotfiles.replace"]).assert().success().stdout("true\n");
    env.cozydot().args(["config", "get"]).assert().success().stdout(predicate::str::contains("skills:\n"));

    env.write_config("skills: [a/b@c]\ndesktop: null\n");
    env.cozydot().args(["config", "get", "skills"]).assert().success().stdout("- a/b@c\n");
    let removed = env.cozydot().args(["config", "get", "desktop"]).assert().failure();
    removed.stdout("").stderr(predicate::str::contains("unknown key `desktop`"));
}

#[test]
fn config_set_creates_missing_file_with_only_that_key() {
    let env = TestEnv::new();
    env.cozydot().args(["config", "set", "dotfiles.replace", "false"]).assert().success();
    let text = fs::read_to_string(env.root().join("cozydot/config.yaml")).unwrap();
    assert_eq!(text, "dotfiles:\n  replace: false\n");
    env.cozydot().args(["config", "get", "dotfiles.replace"]).assert().success().stdout("false\n");
}

#[test]
fn config_set_keeps_comments_and_inline_lists() {
    let env = TestEnv::new();
    env.write_config("# mine\nskills: [a/b@c, d/e@f] # pinned\ndotfiles:\n  # keep files\n  replace: true\n");
    env.cozydot().args(["config", "set", "dotfiles.replace", "false"]).assert().success();
    env.cozydot().args(["config", "set", "tools.node", "lts"]).assert().success();
    let text = fs::read_to_string(env.root().join("cozydot/config.yaml")).unwrap();
    let expected =
        "# mine\nskills: [a/b@c, d/e@f] # pinned\ndotfiles:\n  # keep files\n  replace: false\ntools:\n  node: lts\n";
    assert_eq!(text, expected);
}

#[test]
fn config_set_invalid_key_leaves_file_unchanged() {
    let env = TestEnv::new();
    let original = "# mine\ntools: {node: lts}\n";
    env.write_config(original);
    let assert = env.cozydot().args(["config", "set", "tools.nod", "lts"]).assert().failure();
    assert.stderr(predicate::str::contains("tools.nod: unknown field `nod`"));
    assert_eq!(fs::read_to_string(env.root().join("cozydot/config.yaml")).unwrap(), original);
}

#[test]
fn config_create_refuses_existing_file() {
    let env = TestEnv::new();
    let original = "skills: []\n";
    env.write_config(original);
    let assert = env.cozydot().args(["config", "create"]).assert().failure();
    assert.stderr(predicate::str::contains("already exists, remove it first"));
    assert_eq!(fs::read_to_string(env.root().join("cozydot/config.yaml")).unwrap(), original);
}

#[test]
fn config_create_requires_interactive_terminal() {
    let env = TestEnv::new();
    let assert = env.cozydot().args(["config", "create"]).assert().failure();
    assert.stderr(predicate::str::contains("requires an interactive terminal"));
    assert!(!env.root().join("cozydot/config.yaml").exists());
}

#[test]
fn defaults_opt_out_privileged_groups() {
    let env = TestEnv::new();
    env.cozydot().args(["config", "get", "programs.linux.docker.group"]).assert().success().stdout("false\n");
    env.cozydot().args(["config", "get", "programs.linux.libvirt.group"]).assert().success().stdout("false\n");
}
