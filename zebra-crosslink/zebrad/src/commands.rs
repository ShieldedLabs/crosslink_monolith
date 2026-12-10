//! Zebrad Subcommands

#![allow(non_local_definitions)]

use std::path::PathBuf;

use abscissa_core::{config::Override, Command, Configurable, FrameworkError, Runnable};

use crate::config::ZebradConfig;

pub use self::{entry_point::EntryPoint, start::StartCmd};

use self::{
    copy_state::CopyStateCmd, export_chain::ExportChainCmd, fixup_db_stake::FixupDbStakeCmd,
    generate::GenerateCmd, import_chain::ImportChainCmd, tip_height::TipHeightCmd,
    migrate_seed::MigrateSeedCmd,
};

pub mod start;

mod copy_state;
mod entry_point;
mod export_chain;
mod fixup_db_stake;
mod generate;
mod import_chain;
mod migrate_seed;
mod tip_height;

#[cfg(test)]
mod tests;

use ZebradCmd::*;

/// Zebrad Configuration Filename
pub const CONFIG_FILE: &str = "crosslink_s1_v2_zebrad.toml";

/// Write a command failure synchronously because an immediate exit skips the logging worker.
fn exit_with_error(code: i32, event: &str, message: std::fmt::Arguments<'_>) -> ! {
    let _ = zebra_logging::write_diagnostic(
        std::io::stderr(),
        tracing::Level::ERROR,
        event,
        &message.to_string(),
    );
    std::process::exit(code)
}

/// Zebrad Subcommands
#[derive(Command, Debug, clap::Subcommand)]
pub enum ZebradCmd {
    /// The `copy-state` subcommand, used to debug cached chain state (expert users only)
    // TODO: hide this command from users in release builds (#3279)
    CopyState(CopyStateCmd),

    /// Write the chain on disk, from genesis to a height, to a chain prefix file
    ExportChain(ExportChainCmd),

    /// Check the state cache's aggregated-stakes rows and repair any missing ones
    FixupDbStake(FixupDbStakeCmd),

    /// Generate a default `zebrad.toml` configuration
    Generate(GenerateCmd),

    /// Start the node and load a chain prefix file into it
    ImportChain(ImportChainCmd),

    /// Explicitly move an existing seed out of the chain cache
    MigrateSeed(MigrateSeedCmd),

    /// Start the application (default command)
    Start(StartCmd),

    /// Print the tip block height of Zebra's chain state on disk
    TipHeight(TipHeightCmd),
}

impl ZebradCmd {
    /// Returns true if this command is a server command.
    ///
    /// Servers load extra components, and use the configured tracing filter.
    ///
    /// For example, `Start` acts as a Zcash node.
    pub(crate) fn is_server(&self) -> bool {
        // List all the commands, so new commands have to make a choice here
        match self {
            // Commands that run as a configured server
            CopyState(_) | ImportChain(_) | Start(_) => true,

            // Utility commands that don't use server components
            ExportChain(_) | FixupDbStake(_) | Generate(_) | MigrateSeed(_) | TipHeight(_) => false,
        }
    }

    /// Returns true if this command shows the Zebra intro logo and text.
    ///
    /// For example, `Start` acts as a Zcash node.
    pub(crate) fn uses_intro(&self) -> bool {
        // List all the commands, so new commands have to make a choice here
        match self {
            // Commands that need an intro
            ImportChain(_) | Start(_) => true,

            // Utility commands
            CopyState(_) | ExportChain(_) | FixupDbStake(_) | Generate(_) | MigrateSeed(_) | TipHeight(_) => false,
        }
    }

    /// Returns true if this command should ignore errors when
    /// attempting to load a config file.
    pub(crate) fn should_ignore_load_config_error(&self) -> bool {
        matches!(self, ZebradCmd::Generate(_))
    }

    /// Returns the default log level for this command, based on the `verbose` command line flag.
    ///
    /// Some commands need to be quiet by default.
    pub(crate) fn default_tracing_filter(&self, verbose: bool) -> &'static str {
        let only_show_warnings = match self {
            // Commands that generate quiet output by default.
            // This output:
            // - is used by automated tools, or
            // - needs to be read easily.
            ExportChain(_) | FixupDbStake(_) | Generate(_) | MigrateSeed(_) | TipHeight(_) => true,

            // Commands that generate informative logging output by default.
            CopyState(_) | ImportChain(_) | Start(_) => false,
        };

        if only_show_warnings && !verbose {
            "warn"
        } else if only_show_warnings || !verbose {
            "info"
        } else {
            "debug"
        }
    }
}

impl Runnable for ZebradCmd {
    fn run(&self) {
        match self {
            CopyState(cmd) => cmd.run(),
            ExportChain(cmd) => cmd.run(),
            FixupDbStake(cmd) => cmd.run(),
            Generate(cmd) => cmd.run(),
            ImportChain(cmd) => cmd.run(),
            MigrateSeed(cmd) => cmd.run(),
            Start(cmd) => cmd.run(),
            TipHeight(cmd) => cmd.run(),
        }
    }
}

/// This trait allows you to define how application configuration is loaded.
impl Configurable<ZebradConfig> for ZebradCmd {
    /// Location of the configuration file
    fn config_path(&self) -> Option<PathBuf> {
        let if_exists = |f: PathBuf| if f.exists() { Some(f) } else { None };

        dirs::preference_dir()
            .map(|path| path.join(CONFIG_FILE))
            .and_then(if_exists)

        // Note: Changes in how configuration is loaded may need usage
        // edits in generate.rs
    }

    /// Apply changes to the config after it's been loaded, e.g. overriding
    /// values in a config file using command-line options.
    ///
    /// This can be safely deleted if you don't want to override config
    /// settings from command-line options.
    fn process_config(&self, config: ZebradConfig) -> Result<ZebradConfig, FrameworkError> {
        match self {
            ZebradCmd::Start(cmd) => cmd.override_config(config),
            ZebradCmd::ImportChain(cmd) => cmd.override_config(config),
            _ => Ok(config),
        }
    }
}
