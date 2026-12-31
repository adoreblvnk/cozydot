<div align="center"> <!-- use align as CSS is not allowed on GitHub markdown https://github.com/orgs/community/discussions/22728 -->
  <img src="assets/logo.png" alt="" width="100" />
  <h1>cozydot</h1> <!-- Project Name -->
  <p> <!-- Description -->
    Declarative system setup & dotfile manager for Linux & macOS
  </p>
  <p> <!-- Built With -->
    Built With: Rust &bull; <a href="https://www.gnu.org/software/stow">GNU Stow</a>
  </p>
</div>

---

<details>
<summary>Table of Contents</summary>

- [About](#about)
  - [Why cozydot](#why-cozydot)
  - [Supported platforms](#supported-platforms)
- [Demo](#demo)
- [Getting Started](#getting-started)
  - [Installation](#installation)
  - [Execution](#execution)
  - [Uninstall](#uninstall)
- [Usage](#usage)
  - [Configuration](#configuration)
  - [Development](#development)
- [Roadmap](#roadmap)
</details>

## About

Setting up a new computer on Linux or macOS typically requires running many commands: adding GPG keys, configuring 3rd-party APT repositories, downloading binaries, managing dotfiles, & tweaking desktop preferences.

cozydot is built around 2 core principles:
- **Declarative by design:** The entire machine state lives in 1 config file (`config.yaml`) applied idempotently, rather than fragile setup scripts.
- **Native with zero lock-in:** cozydot provisions through official OS tools & standard upstream paths. If cozydot is uninstalled, the system remains manageable from official docs.

### Why cozydot

- **Sane defaults out of the box:** `cozydot apply` works with no config at all. Your `config.yaml` holds only what you change, & default updates reach you on every cozydot update.
- **Idempotent apply:** `cozydot apply` ensures the desired setup without duplication. Repeated runs have no side effects.
- **Full lifecycle updates:** `cozydot update` keeps system packages, Flatpaks, Homebrew, language toolchains, & fonts up to date.
- **Pick what you need:** `cozydot apply skills` installs only the agent skills & `cozydot apply dotfiles zed` links only the Zed config, without sudo when the tools they need are present.

### Supported platforms

- **Linux (`x86_64`, `aarch64`)**: Debian 13 (Trixie) & Ubuntu (including WSL).
- **macOS (`aarch64`)**: Apple Silicon (`aarch64-apple-darwin`).

## Demo

## Getting Started

### Installation

Install the latest pre-compiled binary:

```sh
curl -fsSL https://raw.githubusercontent.com/adoreblvnk/cozydot/master/install.sh | sh
```

To build & install from source:

```bash
git clone https://github.com/adoreblvnk/cozydot.git
cd cozydot
cargo install --path . --root ~/.local --locked
```

### Execution

```bash
# apply the defaults to this host
cozydot apply
# or start from a preset: cli, vm, none or full
cozydot config use cli
# change 1 setting, e.g. keep existing files instead of replacing them
cozydot config set dotfiles.replace false
# optional: validate config for host
cozydot check
# update cozydot, enabled software & built-in dotfiles
cozydot update
```

### Uninstall

```bash
# keep dotfiles as plain files, then remove cozydot, its config & data
cozydot unlink
rm ~/.local/bin/cozydot
rm -rf ~/.config/cozydot ~/.local/share/cozydot
```

## Usage

- `cozydot apply [stage [item…]]` \
  Applies config to the host. Stages run in order: `system`, `packages`, `tools`, `fonts`, `dotfiles`, `skills`, `programs`, `desktop`. When a stage fails, stages that depend on it are skipped & the rest still run. `apply <stage>` runs 1 stage & installs only the commands it needs (`stow`, `bunx`, `curl`, `unzip`). Only `dotfiles` & `skills` take items, such as `cozydot apply skills impeccable`. sudo is asked for only when a stage needs it.
- `cozydot check` \
  Validates `config.yaml` merged over the defaults against schema constraints & detected platform capabilities without changing system state.
- `cozydot unlink [package…]` \
  Replaces dotfile symlinks in `$HOME` with standalone copies so cozydot stops managing them. Files cozydot replaced earlier stay in `~/.local/state/cozydot/dotfile-backups`.
- `cozydot update [--self]` \
  Updates cozydot, then runs each section's `update` policy: APT (`upgrade` / `full-upgrade`), Flatpak, Homebrew formulae & casks, toolchains, global npm packages, & Nerd Fonts. Built-in dotfiles refresh afterwards. `--self` updates only the binary.
- `cozydot config get [key]` \
  Prints the current config, or 1 key such as `skills`.
- `cozydot config set <key> <value>` \
  Sets 1 key in `config.yaml`, keeping comments & formatting. The value is YAML: `false`, `latest`, `[a, b]` or `null`.
- `cozydot config create` \
  Interactively creates `config.yaml` from bundled defaults & presets. Refuses when `config.yaml` exists or stdin is not a terminal.
- `cozydot config use <preset>` \
  Writes a preset as `config.yaml`: `cli` (headless), `vm` (virtual machines), `none` (blank slate) or `full` (defaults plus optional non-conflicting apps, tools, fonts & skills). Refuses when `config.yaml` exists.

### Configuration

`~/.config/cozydot/config.yaml` holds only your changes, merged over the [defaults](configs/config.yaml):
- a missing key keeps the default
- a map key changes only that key
- a list replaces the default list
- `null` removes the default, e.g. `desktop: null`

```yaml
system:   # OS settings per platform (sudo group, unattended upgrades)
packages: # APT repos, Flatpaks, Homebrew formulae & casks, GitHub binaries
tools:    # Rust, Bun, Python (uv), Go, npm
fonts:    # Nerd Font families
dotfiles: # Stow packages (all, linux, macos)
skills:   # agent skills
programs: # post-install steps (Docker / libvirt)
desktop:  # Theme (dark/light), GNOME extensions, macOS defaults
```

Built-in dotfiles live in `~/.local/share/cozydot/dotfiles` & refresh on update. A package you edit there is left alone. To own a package, move it to `~/.config/cozydot/dotfiles/<package>`, which wins over the built-in one. `~/.config/cozydot` is a plain directory, so you can push it to your own git repo & clone it on the next machine.

### Package sources

cozydot installs packages in a fixed preference order so system tools stay native & easy to maintain:

1. **APT** for OS & hardware-coupled packages (Linux)
2. **Homebrew** for cross-platform CLI tools & desktop casks
3. **Signed 3rd-party APT repos** for vendor packages not in distro repos (`docker`, `librewolf`, `wezterm`)
4. **Flatpak** for sandboxed Linux desktop apps
5. **Direct binaries** for release artifacts without a maintained repo (`bitwarden`)

See [docs/philosophy.md](docs/philosophy.md) for the reasoning behind these choices, Debian defaults, package manager tradeoffs & app picks.

### Privacy

cozydot collects no telemetry itself. Two tools it invokes ship opt-out telemetry by default:

- **Homebrew:** set `HOMEBREW_NO_ANALYTICS=1` in your shell to disable Homebrew analytics.
- **`skills` CLI:** set `DO_NOT_TRACK=1` (see [donottrack.sh](https://donottrack.sh)) to disable `skills` CLI telemetry.

### Development

```bash
# format check & lints
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
# run test suite
cargo test --locked --all-targets --all-features
# documentation
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps
# bump version (patch, minor, or major)
scripts/bump-version.sh [patch|minor|major]
# build release binary & checksum
scripts/package-release.sh
```

## Roadmap

- Update managed Deb & AppImage binaries from configured release sources.

## License <!-- omit in toc -->

Distributed under the MIT License.

## Credits <!-- omit in toc -->

- [adore_blvnk](https://x.com/adore_blvnk)

<!-- Inspired by Best-README-Template (https://github.com/othneildrew/Best-README-Template) -->
<!-- Table of Contents generated by Markdown All in One (https://github.com/yzhang-gh/vscode-markdown) -->

<!-- Helpful notes:
- insert a centred image:
  <div align=center><img src="" alt="" width=750></div>
-->
