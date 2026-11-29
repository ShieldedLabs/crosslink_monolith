use abscissa_core::{Application, Command, Runnable};
use clap::Parser;

use crate::prelude::APPLICATION;

#[derive(Command, Debug, Default, Parser)]
pub struct MigrateSeedCmd;

impl Runnable for MigrateSeedCmd {
    #[allow(clippy::print_stderr)]
    fn run(&self) {
        match crate::seed::migrate(&APPLICATION.config()) {
            Ok(path) => eprintln!(
                "Seed file available at {}. Please back it up securely.",
                path.display(),
            ),
            Err(error) => {
                eprintln!("migrate-seed failed: {error:#}");
                std::process::exit(1);
            }
        }
    }
}
