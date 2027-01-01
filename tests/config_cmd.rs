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
    assert_eq!(fs::read_to_string(env.root().join("cozydot/config.yaml")).unwrap(), "dotfiles:\n  replace: false\n");
    env.cozydot().args(["config", "get", "dotfiles.replace"]).assert().success().stdout("false\n");
}

#[test]
fn config_defaults_prints_commented_bundle() {
    let env = TestEnv::new();
    let defaults = env.cozydot().args(["config", "defaults"]).assert().success();
    defaults.stdout(include_str!("../configs/config.yaml"));
}

#[test]
fn config_set_keeps_comments_and_inline_lists() {
    let env = TestEnv::new();
    env.write_config("# mine\nskills: [a/b@c, d/e@f] # pinned\ndotfiles:\n  # keep files\n  replace: true\n");
    env.cozydot().args(["config", "set", "dotfiles.replace", "false"]).assert().success();
    env.cozydot().args(["config", "set", "tools.bun.enabled", "true"]).assert().success();
    let text = fs::read_to_string(env.root().join("cozydot/config.yaml")).unwrap();
    assert_eq!(
        text,
        "# mine\nskills: [a/b@c, d/e@f] # pinned\ndotfiles:\n  # keep files\n  replace: false\ntools:\n  bun:\n    enabled: true\n"
    );
}

#[test]
fn config_set_invalid_key_leaves_file_unchanged() {
    let env = TestEnv::new();
    let original = "# mine\ntools: {bun: {enabled: true}}\n";
    env.write_config(original);
    let assert = env.cozydot().args(["config", "set", "tools.bu", "true"]).assert().failure();
    assert.stderr(predicate::str::contains("tools.bu: unknown field `bu`"));
    assert_eq!(fs::read_to_string(env.root().join("cozydot/config.yaml")).unwrap(), original);
}

#[test]
fn defaults_opt_out_privileged_groups() {
    let env = TestEnv::new();
    env.cozydot().args(["config", "get", "programs.linux.docker.group"]).assert().success().stdout("false\n");
    env.cozydot().args(["config", "get", "programs.linux.libvirt.group"]).assert().success().stdout("false\n");
    env.cozydot().args(["config", "get", "programs.linux.tailscale.operator"]).assert().success().stdout("false\n");
    env.cozydot().args(["config", "get", "desktop.linux.gnome.app_indicator"]).assert().success().stdout("true\n");
    env.cozydot()
        .args(["config", "get", "desktop.linux.gnome.idle.disable_ac_suspend"])
        .assert()
        .success()
        .stdout("false\n");
    env.cozydot().args(["config", "set", "tools.rust.update", "false"]).assert().success();
    env.cozydot().args(["config", "get", "tools.rust.update"]).assert().success().stdout("false\n");
    env.cozydot().args(["config", "get", "tools.python.update"]).assert().success().stdout("true\n");
}
