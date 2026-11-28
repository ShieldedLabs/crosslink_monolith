//! Explicit relocation of an existing seed, without changing wallet or finalizer keys.

use abscissa_core::{Application, Command, Runnable};
use clap::Parser;

use crate::prelude::APPLICATION;

/// Move the legacy cache-local seed to durable storage; never generate or replace a seed
#[derive(Command, Debug, Default, Parser)]
pub struct MigrateSeedCmd;

impl Runnable for MigrateSeedCmd {
    #[allow(clippy::print_stderr)]
    fn run(&self) {
        match crate::seed::migrate(&APPLICATION.config()) {
            Ok(path) => eprintln!(
                "Seed available at {}. Wallet and default-finalizer derivation are unchanged. \
                 Keep a secure backup. Older binaries require restoring this same seed to their \
                 legacy location before starting; never run both nodes at once.",
                path.display(),
            ),
            Err(error) => {
                eprintln!("migrate-seed failed: {error:#}");
                std::process::exit(1);
            }
        }
    }
}
