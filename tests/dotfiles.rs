//! Dotfiles: conflicts, the 2 source folders & refreshing built-in packages

#[allow(dead_code)]
mod util;

use predicates::prelude::*;
use sha2::{Digest, Sha256};
use std::fs;
use util::{MINIMAL_CONFIG, TestEnv};

const BAT_CONFIG: &str = include_str!("../dotfiles/bat/.config/bat/config");

fn logging_stow(env: &TestEnv) -> std::path::PathBuf {
    let log = env.root().join("stow-calls");
    env.mock("stow", &format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\n", log.display()));
    log
}

// a conflicting ~/.bashrc stops apply dotfiles unless replace backs it up first
#[test]
fn apply_dotfiles_backs_up_conflicts_only_with_replace() {
    let env = TestEnv::new();
    // --simulate reports a conflict, real runs succeed
    env.mock("stow", "#!/bin/sh\ncase \"$*\" in *--simulate*) exit 2 ;; *) exit 0 ;; esac\n");
    let packages = "dotfiles: {all: [], linux: [], macos: []}";
    env.write_config(&MINIMAL_CONFIG.replace(packages, "dotfiles: {replace: false, all: [bash]}"));
    fs::create_dir_all(env.root().join("cozydot/dotfiles/bash")).unwrap();
    fs::write(env.root().join("cozydot/dotfiles/bash/.bashrc"), "cozydot bashrc\n").unwrap();
    fs::write(env.home().join(".bashrc"), "user bashrc\n").unwrap();

    env.cozydot().args(["apply", "dotfiles"]).assert().failure().stderr(predicate::str::contains("stow"));
    assert_eq!(fs::read_to_string(env.home().join(".bashrc")).unwrap(), "user bashrc\n");

    env.write_config(&MINIMAL_CONFIG.replace(packages, "dotfiles: {replace: true, all: [bash]}"));
    env.cozydot().args(["apply", "dotfiles"]).assert().success();
    assert!(!env.home().join(".bashrc").exists());
    let backups = env.state_home().join("cozydot/dotfile-backups");
    let backup = fs::read_dir(backups).unwrap().next().unwrap().unwrap().path().join("bash/.bashrc");
    assert_eq!(fs::read_to_string(backup).unwrap(), "user bashrc\n");
}

// an old store refreshes per package: unmodified replaced, modified kept with a hint, removed upstream deleted
#[test]
fn refresh_replaces_only_unmodified_packages() {
    let env = TestEnv::new();
    let stow_log = logging_stow(&env);
    env.write_config(&MINIMAL_CONFIG.replace("dotfiles: {all: [], linux: [], macos: []}", "dotfiles: {all: [bat]}"));
    let store = env.data_home().join("cozydot");
    let dotfiles = store.join("dotfiles");

    // unmodified bat holds old content that its manifest line still matches
    fs::create_dir_all(dotfiles.join("bat/.config/bat")).unwrap();
    fs::write(dotfiles.join("bat/.config/bat/config"), "old bat\n").unwrap();
    // modified zed differs from its manifest line
    fs::create_dir_all(dotfiles.join("zed")).unwrap();
    fs::write(dotfiles.join("zed/settings.json"), "my edit\n").unwrap();
    // retired was dropped upstream & is unmodified
    fs::create_dir_all(dotfiles.join("retired")).unwrap();
    fs::write(dotfiles.join("retired/.retiredrc"), "gone\n").unwrap();
    let sha = |text: &str| Sha256::digest(text).iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    let manifest = format!(
        "{}  bat/.config/bat/config\n{}  retired/.retiredrc\n{}  zed/settings.json\n",
        sha("old bat\n"),
        sha("gone\n"),
        sha("cozydot zed\n")
    );
    fs::write(store.join("manifest"), manifest).unwrap();
    fs::write(store.join("version"), "0.0.1\n").unwrap();

    let refreshed = env.cozydot().args(["apply", "dotfiles"]).assert().success();
    refreshed.stderr(
        predicate::str::contains("zed: modified, skipped update")
            .and(predicate::str::contains("keep & share it: cozydot override zed"))
            .and(predicate::str::contains("reset it: rm -rf")),
    );

    assert_eq!(fs::read_to_string(dotfiles.join("bat/.config/bat/config")).unwrap(), BAT_CONFIG);
    assert_eq!(fs::read_to_string(dotfiles.join("zed/settings.json")).unwrap(), "my edit\n");
    assert!(!dotfiles.join("retired").exists());
    assert_eq!(fs::read_to_string(store.join("version")).unwrap().trim(), env!("CARGO_PKG_VERSION"));

    // stow -D ran for bat & retired before they were replaced, never for zed
    let stow = fs::read_to_string(stow_log).unwrap();
    let removal = stow.lines().find(|line| line.contains(" -D ")).unwrap_or_else(|| panic!("no stow -D in {stow}"));
    assert!(removal.contains("bat") && removal.contains("retired") && !removal.contains("zed"), "{removal}");
}

// deleting a built-in package dir & re-running restores it, which is how the reset hint works
#[test]
fn refresh_restores_deleted_package() {
    let env = TestEnv::new();
    logging_stow(&env);
    env.write_config(&MINIMAL_CONFIG.replace("dotfiles: {all: [], linux: [], macos: []}", "dotfiles: {all: [bat]}"));
    let bat = env.data_home().join("cozydot/dotfiles/bat");

    env.cozydot().args(["apply", "dotfiles", "bat"]).assert().success();
    assert!(bat.join(".config/bat/config").is_file());

    fs::remove_dir_all(&bat).unwrap();
    env.cozydot().args(["apply", "dotfiles", "bat"]).assert().success();
    assert_eq!(fs::read_to_string(bat.join(".config/bat/config")).unwrap(), BAT_CONFIG);
}

// override copies the built-in package (keeping local edits), unstows it & re-links from the user dir
#[test]
fn override_copies_built_in_and_switches_stow_source() {
    let env = TestEnv::new();
    let stow_log = logging_stow(&env);
    env.write_config(&MINIMAL_CONFIG.replace("dotfiles: {all: [], linux: [], macos: []}", "dotfiles: {all: [bat]}"));
    let builtin = env.data_home().join("cozydot/dotfiles/bat/.config/bat/config");
    let user = env.root().join("cozydot/dotfiles/bat/.config/bat/config");

    env.cozydot().args(["apply", "dotfiles", "bat"]).assert().success();
    fs::write(&builtin, "local edit\n").unwrap();

    env.cozydot().args(["override", "bat"]).assert().success();
    assert_eq!(fs::read_to_string(&user).unwrap(), "local edit\n");
    assert!(!env.data_home().join("cozydot/dotfiles/bat").exists());

    let stow = fs::read_to_string(&stow_log).unwrap();
    let calls: Vec<&str> = stow.lines().collect();
    assert!(calls.iter().any(|line| line.contains(" -D ") && line.contains("data/cozydot/dotfiles")));
    assert!(calls.last().unwrap().contains("cozydot/dotfiles") && calls.last().unwrap().ends_with("bat"));

    // overriding again refuses to overwrite an existing personal copy
    env.cozydot().args(["override", "bat"]).assert().failure().stderr(predicate::str::contains("already exists"));
}
