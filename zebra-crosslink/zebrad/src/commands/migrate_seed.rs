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
            Ok(done) => {
                let cache = config.state.cache_dir.display();
                let seed = done.seed.display();
                let old = crate::seed::old_cache_path(&config);
                match (&done.cache_from, &old) {
                    (Some(from), _) => eprintln!("Renamed chain data {} -> {cache}.", from.display()),
                    (None, Some(old)) => eprintln!(
                        "Found no chain data at {} to rename. Chain data is at {cache}.",
                        old.display()
                    ),
                    (None, None) => eprintln!("Chain data is at {cache}."),
                }
                match &done.seed_from {
                    Some(from) => eprintln!(
                        "Moved seed {} -> {seed}. Please back it up securely.",
                        from.display()
                    ),
                    None => eprintln!(
                        "Found no seed at {} to move. Your seed is already at {seed}.",
                        crate::seed::earliest_legacy_path(&config).display()
                    ),
                }
                if done.cache_from.is_none() && done.seed_from.is_none() {
                    eprintln!("Nothing was changed.");
                }
            }
            Err(error) => {
                super::exit_with_error(
                    1,
                    "seed.migration_failed",
                    format_args!("migrate-seed failed: {error:#}"),
                );
            }
        }
    }
}
