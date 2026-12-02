use abscissa_core::{Application, Command, Runnable};
use clap::Parser;

use crate::prelude::APPLICATION;

#[derive(Command, Debug, Default, Parser)]
pub struct MigrateSeedCmd;

impl Runnable for MigrateSeedCmd {
    #[allow(clippy::print_stderr)]
    fn run(&self) {
        let config = APPLICATION.config();
        match crate::seed::migrate(&config) {
            Ok(path) => eprintln!(
                "Chain data at {}.\nSeed file available at {}. Please back it up securely.",
                config.state.cache_dir.display(),
                path.display(),
            ),
            Err(error) => {
                eprintln!("migrate-seed failed: {error:#}");
                std::process::exit(1);
            }
        }
    }
}
