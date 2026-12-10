//! `import-chain` subcommand - builds a new state from a chain prefix file and runs a node on it
//! (#241).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use abscissa_core::{config, Application, Command, FrameworkError, Runnable};
use clap::Parser;

use crate::{commands::StartCmd, config::ZebradConfig, prelude::APPLICATION};

/// Build a new state from a chain prefix file and run a node on it
///
/// The configured state is never touched: the node runs on a new, empty state directory, by
/// default one beside the configured one named for the file, and the command refuses a
/// directory that already holds anything. Every block in the file goes through the node's normal
/// admission paths, so the state comes out as a node following that chain would have built it.
/// The node keeps running afterwards, unless `--exit` stops it with a status that says how the
/// import went.
///
/// An import requires an unused `--seed-file` outside the chain cache. Its wallet and default
/// finalizer key are new unless `--keep-identity` copies the configured node's seed instead.
/// Transport identity remains controlled by `state.network_identity_seed_string`.
#[derive(Command, Debug, Default, Parser)]
pub struct ImportChainCmd {
    /// The file to load.
    #[clap(help = "the chain prefix file to load (.zeccltf), as written by export-chain")]
    input: PathBuf,

    /// The new state directory.
    #[clap(
        long,
        short,
        help = "the new state directory to build, which must be empty or absent \
                [default: beside the configured one, named for the file]"
    )]
    cache_dir: Option<PathBuf>,

    /// Durable seed path for the imported node, outside both state directories.
    #[clap(long, help = "unused absolute seed path outside the chain cache; required for this separate node")]
    seed_file: PathBuf,

    /// Skip the PoW blocks' proof, signature and script checks.
    #[clap(
        long,
        help = "skip proof, signature and script verification of the file's PoW blocks; \
                every other check still runs. Only for files from a node you trust"
    )]
    trusted: bool,

    /// The last PoW height to load.
    #[clap(
        long,
        help = "the last PoW height to load: the file runs up to its first PoW block above it, \
                and nothing after that runs, appended scenario instructions included \
                [default: the whole file]"
    )]
    height: Option<u32>,

    /// Run as the configured node.
    #[clap(
        long,
        help = "copy the configured node's durable seed to --seed-file, preserving its wallet \
                and finalizer identity. Stop the configured node first and never run both \
                finalizers at once. Migrate a legacy seed before importing \
                [default: generate a fresh seed for the imported node]"
    )]
    keep_identity: bool,

    /// Stop the node when the import finishes.
    #[clap(
        long,
        help = "stop the node when the import finishes, exiting with status 0 if every \
                instruction did what the file expects and 1 if not or the file could not be \
                loaded [default: keep the node running]"
    )]
    exit: bool,

    /// Keep the configured peers and internal miner.
    #[clap(
        long,
        help = "keep the configured PoW and BFT peers and the internal miner while loading; \
                by default the node is isolated so that only the file's blocks reach it"
    )]
    connect: bool,
}

/// The configured state, as it was before `override_config` pointed the node at the new one.
static CONFIGURED_NODE: OnceLock<ZebradConfig> = OnceLock::new();

impl ImportChainCmd {
    /// Copies the configured node's durable seed into `target`, and carries its tenderlink WAL,
    /// the record of every height and round its key signed, into the new state, or says why it
    /// cannot. Without the WAL the rebuilt node could sign a height its key already signed, with
    /// another value.
    fn keep_identity(&self, target: &Path) -> Result<(), String> {
        let configured = CONFIGURED_NODE.get().expect("override_config runs before run");
        // `copy_for_import` refuses while the configured node runs, before anything is carried.
        let records = zebra_state::new_network::bft::read_tenderlink_wal(&configured.state, &configured.network.network)
            .map_err(|err| format!("cannot read the configured node's tenderlink WAL, the record of what its key signed: {err}"))?;
        crate::seed::copy_for_import(configured, target).map_err(|err| format!("{err:#}"))?;
        tracing::info!("import-chain: carrying {} tenderlink WAL records from the configured node", records.len());
        *zebra_state::new_network::bft::CARRIED_TENDERLINK_WAL.lock().unwrap() = Some(records);
        Ok(())
    }

    /// The state directory the import builds, given the configured one.
    fn target(&self, configured: &Path) -> PathBuf {
        self.cache_dir.clone().unwrap_or_else(|| {
            let stem = self
                .input
                .file_stem()
                .map_or_else(|| "chain-prefix".into(), |stem| stem.to_string_lossy());
            let mut name = configured.file_name().unwrap_or_default().to_os_string();
            name.push(format!("-import-{stem}"));
            configured.with_file_name(name)
        })
    }
}

impl Runnable for ImportChainCmd {
    fn run(&self) {
        // `override_config` has already pointed the state at the target.
        let config = APPLICATION.config();
        let target = config.state.cache_dir.clone();
        let seed = match crate::seed::path(&config) {
            Ok(path) => path,
            Err(err) => super::exit_with_error(
                2,
                "chain.import_failed",
                format_args!("import-chain: {err:#}"),
            ),
        };
        let mut source_config = CONFIGURED_NODE.get().expect("override_config runs before run").clone();
        source_config.crosslink.seed_file = Some(seed.clone());
        if let Err(err) = crate::seed::path(&source_config) {
            super::exit_with_error(
                2,
                "chain.import_failed",
                format_args!("import-chain: {err:#}"),
            );
        }
        if !matches!(std::fs::symlink_metadata(&seed), Err(err) if err.kind() == std::io::ErrorKind::NotFound)
        {
            super::exit_with_error(
                2,
                "chain.import_failed",
                format_args!(
                    "import-chain: seed destination {} must be absent and accessible",
                    seed.display()
                ),
            );
        }
        let occupied =
            std::fs::read_dir(&target).map_or(false, |mut entries| entries.next().is_some());
        if occupied {
            super::exit_with_error(
                2,
                "chain.import_failed",
                format_args!(
                    "import-chain: {} is not empty. A chain prefix is imported into a new state; \
                     delete it or choose another directory with --cache-dir. To keep the configured \
                     node's identity, use --keep-identity rather than copying its secret.seed in.",
                    target.display(),
                ),
            );
        }
        // Read before anything else is copied, and before the node starts: tenderlink takes the
        // last TFC it loads as its signing floor.
        let import = match zebra_crosslink::chain_prefix::ChainImport::read(self.input.clone(), self.trusted, self.height, self.exit) {
            Ok(import) => import,
            Err(err) => {
                super::exit_with_error(
                    if self.exit { 1 } else { 2 },
                    "chain.import_failed",
                    format_args!("import-chain: {err}"),
                );
            }
        };
        if self.keep_identity {
            if let Err(why) = self.keep_identity(&seed) {
                super::exit_with_error(
                    2,
                    "chain.import_failed",
                    format_args!("import-chain: --keep-identity: {why}."),
                );
            }
            tracing::info!("import-chain: running as the configured node, with its secret.seed");
        }
        tracing::info!("import-chain: building a new state at {}", target.display());
        if let Some(last_tfc) = import.last_tfc {
            tracing::info!(
                "import-chain: up to BFT height {}, the last TFC the file loads, tenderlink signs nothing \
                 at a height this node holds no WAL record of",
                last_tfc.0,
            );
        }
        zebra_crosslink::chain_prefix::schedule_import(import);
        StartCmd::default().run();
    }
}

impl config::Override<ZebradConfig> for ImportChainCmd {
    fn override_config(&self, config: ZebradConfig) -> Result<ZebradConfig, FrameworkError> {
        let mut config = StartCmd::default().override_config(config)?;
        let _ = CONFIGURED_NODE.set(config.clone());
        config.state.cache_dir = self.target(&config.state.cache_dir);
        config.crosslink.seed_file = Some(self.seed_file.clone());
        if !self.keep_identity {
            config.crosslink.explicit_bft_key_seed = None;
        }
        // A cookie written where the configured node keeps its own would lock out that node's
        // RPC clients.
        config.rpc.cookie_dir = config.state.cache_dir.clone();
        if !self.connect {
            config.network.initial_mainnet_peers.clear();
            config.network.initial_testnet_peers.clear();
            config.state.network_initial_peers.clear();
            config.crosslink.bft_peers.clear();
            config.mining.internal_miner = false;
        }
        Ok(config)
    }
}
