//! Provision Linux & macOS from one config

use anyhow::Result;
use clap::{CommandFactory, Parser, Subcommand};

use crate::style::ERROR;

mod bundle;
mod config;
mod config_create;
mod config_edit;
mod operations;
mod paths;
mod platform;
mod spinner;
mod stage;
mod style;
mod workflow;

#[derive(Debug, Parser)]
#[command(name = "cozydot", version, about = "Declarative system setup & dotfile manager for Linux & macOS")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Validate config.yaml merged over the defaults
    Check,
    /// Apply config to this host, every stage / 1 stage
    Apply {
        /// Run only this stage, installing the commands it needs
        #[arg(value_enum)]
        stage: Option<stage::Stage>,
        /// Dotfile packages / skills for the `dotfiles` & `skills` stages
        #[arg(requires = "stage")]
        items: Vec<String>,
    },
    /// Replace dotfile symlinks in $HOME with standalone copies & stop managing them
    Unlink {
        /// Dotfile packages to unlink, every configured package when omitted
        packages: Vec<String>,
    },
    /// Update configured software
    Update {
        /// Update only the cozydot binary
        #[arg(long = "self")]
        self_only: bool,
    },
    /// Read & write config.yaml
    #[command(subcommand)]
    Config(ConfigCommand),
}

#[derive(Debug, Subcommand)]
enum ConfigCommand {
    /// Print config.yaml merged over the defaults / 1 dotted key such as `dotfiles.replace`
    Get {
        /// Dotted key such as `packages.linux.apt`, the whole config when omitted
        key: Option<String>,
    },
    /// Set a dotted key in config.yaml, keeping its comments & formatting
    Set {
        /// Dotted key path such as `dotfiles.replace`
        key: String,
        /// Value parsed as YAML, eg `false`, `lts`, `[a, b]`, `{update: true}` / `null`
        value: String,
    },
    /// Interactively create config.yaml from bundled defaults
    Create,
    /// Write a bundled preset as config.yaml
    Use {
        #[arg(value_enum)]
        preset: bundle::Preset,
    },
}

struct ActiveHost {
    config: config::Config,
    platform: platform::Platform,
}

impl ActiveHost {
    fn load() -> Result<Self> {
        let config = config::Config::load(&paths::config_path()?)?;
        let platform = platform::Platform::detect()?;
        // check uses this path too, so host-dependent config errors fail before mutation
        config.validate_for_platform(&platform)?;
        Ok(Self { config, platform })
    }
}

fn main() {
    let result = (|| -> Result<()> {
        let Some(command) = Cli::parse().command else {
            Cli::command().print_help()?;
            println!();
            return Ok(());
        };
        match command {
            Command::Check => {
                ActiveHost::load()?;
                println!("Validated {}", paths::config_path()?.display());
            }
            Command::Apply { stage, items } => {
                let host = ActiveHost::load()?;
                workflow::apply(&host.config, &host.platform, stage, &items)?;
            }
            Command::Unlink { packages } => {
                let host = ActiveHost::load()?;
                workflow::unlink(&host.config, &host.platform, &packages)?;
            }
            Command::Update { self_only: true } => _ = operations::self_update()?,
            Command::Update { self_only: false } => {
                let host = ActiveHost::load()?;
                workflow::update(&host.config, &host.platform)?;
            }
            Command::Config(ConfigCommand::Create) => match config_create::create()? {
                Some(path) => println!("Wrote {}", path.display()),
                None => println!("Canceled, no file written"),
            },
            Command::Config(ConfigCommand::Use { preset }) => {
                println!("Wrote {}", bundle::use_preset(preset)?.display());
            }
            Command::Config(ConfigCommand::Get { key }) => print!("{}", config_edit::get(key.as_deref())?),
            Command::Config(ConfigCommand::Set { key, value }) => {
                config_edit::set(&key, &value)?;
                println!("Wrote {}", paths::config_path()?.display());
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        anstream::eprintln!("{ERROR}error:{ERROR:#} {error}");
        for cause in error.chain().skip(1) {
            // indent multiline causes so command stderr remains under its cause heading
            let cause = cause.to_string().replace('\n', "\n  ");
            eprintln!("\nCaused by:\n  {cause}");
        }
        std::process::exit(1);
    }
}
