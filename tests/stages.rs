//! `apply [stage [item…]]`: item checks, conditional sudo & keep going after a failure

#[allow(dead_code)]
mod util;

use predicates::prelude::*;
use std::fs;
use util::{MINIMAL_CONFIG, TestEnv};

// only dotfiles & skills take items, which must exist in the current config
#[test]
fn apply_rejects_unknown_or_misplaced_items() {
    let env = TestEnv::new();
    env.write_config(MINIMAL_CONFIG);

    let misplaced = env.cozydot().args(["apply", "programs", "foo"]).assert().failure();
    misplaced.stderr(predicate::str::contains("takes no items"));

    let skill = env.cozydot().args(["apply", "skills", "nope"]).assert().failure();
    skill.stderr(predicate::str::contains("\"nope\"").and(predicate::str::contains("config get skills")));

    let package = env.cozydot().args(["apply", "dotfiles", "nope"]).assert().failure();
    package.stderr(predicate::str::contains("\"nope\""));
}

// apply dotfiles with stow present links without ever asking for sudo
#[test]
fn apply_dotfiles_skips_sudo() {
    let env = TestEnv::new();
    let sudo_calls = env.root().join("sudo-calls");
    env.mock("sudo", &format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\n", sudo_calls.display()));
    let stow_calls = env.root().join("stow-calls");
    env.mock("stow", &format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\n", stow_calls.display()));
    env.write_config(&MINIMAL_CONFIG.replace("dotfiles: {all: [], linux: [], macos: []}", "dotfiles: {all: [bat]}"));

    env.cozydot().args(["apply", "dotfiles", "bat"]).assert().success();

    assert!(!sudo_calls.exists(), "apply dotfiles invoked sudo");
    let stow = fs::read_to_string(stow_calls).unwrap();
    assert!(stow.contains("cozydot/dotfiles") && stow.ends_with("bat\n"), "unexpected stow call: {stow}");
}

// a failed stage skips its dependents while independent later stages still run
#[test]
#[cfg(target_os = "linux")]
fn apply_keeps_going_after_failure() {
    let env = TestEnv::new();
    env.mock("sudo", "#!/bin/sh\nexit 0\n");
    // fonts fail to download while dotfiles still link through stow
    env.mock("curl", "#!/bin/sh\nexit 22\n");
    let stow_calls = env.root().join("stow-calls");
    env.mock("stow", &format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\n", stow_calls.display()));
    let config = MINIMAL_CONFIG
        .replace("fonts: null", "fonts: {nerd: [GeistMono]}")
        .replace("dotfiles: {all: [], linux: [], macos: []}", "dotfiles: {all: [bat]}");
    env.write_config(&config);

    let failed = env.cozydot().arg("apply").assert().failure();
    failed.stderr(predicate::str::contains("fonts stage failed").and(predicate::str::contains("failed: fonts")));
    assert!(stow_calls.exists(), "dotfiles did not run after fonts failed");
}

// a failed stage skips every stage that depends on it, directly or through another skipped stage
#[test]
#[cfg(target_os = "linux")]
fn apply_skips_dependents_of_failed_stage() {
    let env = TestEnv::new();
    // sudo -v passes, every privileged write fails, so the 1st stage touching the host fails
    env.mock("sudo", "#!/bin/sh\n[ \"$1\" = -v ] || [ \"$1\" = -n ] && exit 0\nexit 1\n");
    env.mock("dpkg-query", "#!/bin/sh\nexit 1\n");
    env.write_config(MINIMAL_CONFIG);

    let output = env.cozydot().arg("apply").assert().failure().get_output().stderr.clone();
    let stderr = String::from_utf8(output).unwrap();
    // skills depends on tools, which depends on packages
    for note in ["skipped: tools needs packages", "skipped: skills needs tools", "skipped: desktop needs packages"] {
        assert!(stderr.contains(note), "missing {note:?} in {stderr}");
    }
    assert!(stderr.contains("failed: "), "no failure summary in {stderr}");
}

// skills::install omits `--agent universal` so the CLI detects installed coding agents
#[test]
fn apply_skills_lets_cli_detect_installed_agents() {
    let env = TestEnv::new();
    let npx_calls = env.root().join("npx-calls");
    env.mock("npx", &format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\n", npx_calls.display()));
    let config = MINIMAL_CONFIG.replace("skills: []", "skills: [pbakaus/impeccable@impeccable]");
    env.write_config(&config);

    env.cozydot().args(["apply", "skills", "impeccable"]).assert().success();

    let call = fs::read_to_string(npx_calls).unwrap();
    assert!(call.contains("skills add pbakaus/impeccable@impeccable"), "unexpected npx call: {call}");
    assert!(!call.contains("--agent") && !call.contains("universal"), "skills call pinned universal agent: {call}");
}

// update skips sudo when no enabled update step needs root
#[test]
fn update_skips_sudo_when_no_root_steps_enabled() {
    let env = TestEnv::new();
    let sudo_calls = env.root().join("sudo-calls");
    env.mock("sudo", &format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\n", sudo_calls.display()));
    env.mock("dpkg-query", "#!/bin/sh\nprintf 'installed\\n'\n");
    let config = "system: null\npackages: null\ntools: null\nfonts: null\ndotfiles: {all: [], linux: [], macos: []}\nskills: []\nprograms: null\ndesktop: null\n";
    env.write_config(config);

    env.cozydot().env("COZYDOT_SELF_UPDATED", "1").arg("update").assert().success();

    assert!(!sudo_calls.exists(), "update invoked sudo without root steps");
}
