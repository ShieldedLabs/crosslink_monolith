//! Explicit migration of identity and consensus records without copying the chain database.

use abscissa_core::{Application, Command, Runnable};
use clap::Parser;
use color_eyre::eyre::{eyre, Result};

use crate::prelude::APPLICATION;

/// Move identity and consensus state out of the chain cache while the node is stopped
#[derive(Command, Debug, Default, Parser)]
pub struct MigrateDataCmd {
    /// Initialize a seed with no legacy database. Only for an identity that has never signed;
    /// never use this to recover a lost durable store.
    #[clap(long)]
    initialize_new_node: bool,
}

impl MigrateDataCmd {
    fn migrate(&self) -> Result<()> {
        let config = APPLICATION.config();
        crate::seed::validate_zcashd(&config)?;
        if crate::seed::legacy_path(&config).try_exists()? {
            crate::seed::migrate(&config)?;
        }
        // Holding the seed lock prevents this identity starting while the databases are copied.
        let seed = crate::seed::load(&config)?;
        zebra_state::durable::prepare(
            &config.state,
            &config.network.network,
            crate::seed::identity(&config, &seed.bytes),
            true,
            self.initialize_new_node || seed.created,
        )
        .map_err(|err| eyre!("{err}"))?;
        Ok(())
    }
}

impl Runnable for MigrateDataCmd {
    #[allow(clippy::print_stderr)]
    fn run(&self) {
        match self.migrate() {
            Ok(()) => eprintln!("Durable data is ready. Back up data_dir and any external seed file. The chain database was not copied. Do not downgrade to a binary that writes signing history in the cache."),
            Err(error) => {
                eprintln!("migrate-data failed: {error:#}");
                std::process::exit(1);
            }
        }
    }
}
