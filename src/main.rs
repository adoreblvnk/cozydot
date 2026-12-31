//! Provision Linux & macOS from one config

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

use anyhow::Result;
use clap::{CommandFactory, Parser, Subcommand};

use crate::style::ERROR;

#[derive(Debug, Parser)]
#[command(name = "cozydot", version, about = "Declarative system setup & dotfile manager for Linux & macOS")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Validate config.yaml
    Check,
    /// Apply config based on config.yaml
    Apply {
        /// Run only this stage & its prerequisites
        #[arg(value_enum)]
        stage: Option<stage::Stage>,
        /// Run only specific items in a stage (for dotfiles & skills)
        #[arg(requires = "stage")]
        items: Vec<String>,
    },
    /// Replace dotfile symlinks with standalone copies so cozydot does not manage them
    Unlink {
        /// Unlink specific dotfile packages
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
    /// Interactively create config.yaml from bundled defaults & presets
    Create,
    /// Print current config
    Get {
        /// Key (eg packages.linux.apt)
        key: Option<String>,
    },
    /// Set a key in config.yaml
    Set {
        /// Key (eg dotfiles.replace)
        key: String,
        /// Value parsed as YAML (eg false, lts, [a, b], {update: true})
        value: String,
    },
    /// Use a bundled preset as config.yaml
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
        // validate host-dependent config before running any command
        config.validate_for_platform(&platform)?;
        Ok(Self { config, platform })
    }
}

fn main() {
    if let Err(error) = run() {
        anstream::eprintln!("{ERROR}error:{ERROR:#} {error}");
        for cause in error.chain().skip(1) {
            // indent multiline causes so command stderr remains under its cause heading
            eprintln!("\nCaused by:\n  {}", cause.to_string().replace('\n', "\n  "));
        }
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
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
        Command::Update { self_only: true } => _ = operations::self_update::run()?,
        Command::Update { self_only: false } => {
            let host = ActiveHost::load()?;
            workflow::update(&host.config, &host.platform)?;
        }
        Command::Config(ConfigCommand::Create) => {
            if let Some(path) = config_create::create()? {
                println!("Wrote {}", path.display());
            }
        }
        Command::Config(ConfigCommand::Get { key }) => print!("{}", config_edit::get(key.as_deref())?),
        Command::Config(ConfigCommand::Set { key, value }) => {
            config_edit::set(&key, &value)?;
            println!("Wrote {}", paths::config_path()?.display());
        }
        Command::Config(ConfigCommand::Use { preset }) => println!("Wrote {}", bundle::use_preset(preset)?.display()),
    }
    Ok(())
}
