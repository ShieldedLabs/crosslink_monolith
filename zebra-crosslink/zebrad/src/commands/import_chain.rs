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
/// A node with a new identity needs an unused `--seed-file` outside the chain cache, for its new
/// wallet and finalizer key. `--keep-identity` instead runs the node as the configured one, on its
/// seed and the tenderlink WAL beside it, in place. Transport identity remains controlled by
/// `state.network_identity_seed_string`.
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

    /// Durable seed path for an imported node with a new identity, outside both state directories.
    #[clap(
        long,
        help = "unused absolute seed path outside the chain cache, for a node with a new identity; \
                required unless --keep-identity"
    )]
    seed_file: Option<PathBuf>,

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
        help = "run as the configured node, on its seed and the tenderlink WAL beside it, in place: \
                nothing is copied, and the seed's lock keeps the configured node stopped while this \
                one runs. Migrate a legacy seed before importing \
                [default: a new identity at --seed-file]"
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
    /// Readies the configured node's identity for this import, which runs on its seed and its
    /// tenderlink WAL, the record of every height and round its key signed, in place; or says why
    /// it cannot. A configured node last run by a release that kept the WAL in its state still
    /// holds its records there, and this node's state is new, so they are taken into the WAL file
    /// now, as that node's own next start would.
    fn keep_identity(&self) -> Result<(), String> {
        use zebra_state::new_network::tenderlink_wal::{wal_path_for_seed, TenderlinkWal};
        let configured = CONFIGURED_NODE.get().expect("override_config runs before run");
        // Loading takes the seed's lock, so this refuses while the configured node runs, and it
        // refuses a seed that still needs `migrate-seed`.
        let seed = crate::seed::load(configured).map_err(|err| format!("{err:#}"))?;
        let wal_path = wal_path_for_seed(&crate::seed::path(configured).map_err(|err| format!("{err:#}"))?);
        let in_state = match zebra_state::new_network::bft::read_tenderlink_wal(&configured.state, &configured.network.network) {
            Ok(records) => records,
            Err(_) if wal_path.exists() => Vec::new(),
            Err(err) => {
                return Err(format!(
                    "the configured node has no tenderlink WAL at {} and its state cannot be read for one, so what its key signed is unknown: {err}",
                    wal_path.display(),
                ))
            }
        };
        if in_state.is_empty() {
            return Ok(());
        }
        let key_seed = crate::commands::start::finalizer_key_seed(configured, &seed.bytes);
        let (_, key) = zebra_crosslink::wallet::bft::finalizer_key_from_seed(key_seed.as_bytes());
        let wal = TenderlinkWal::open(&wal_path, key.0)
            .map_err(|err| format!("cannot open the configured node's tenderlink WAL at {}: {err}", wal_path.display()))?;
        let conflicts = wal
            .take_in(&in_state)
            .map_err(|err| format!("cannot write the configured node's tenderlink WAL at {}: {err}", wal_path.display()))?;
        tracing::info!("import-chain: moved {} tenderlink WAL records from the configured node's state to {}", in_state.len(), wal_path.display());
        if !conflicts.is_empty() {
            tracing::error!("import-chain: the configured node's state and {} held different WAL records for BFT heights {conflicts:?}; this node signs nothing at those heights", wal_path.display());
        }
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
        let configured = CONFIGURED_NODE.get().expect("override_config runs before run");
        match (self.keep_identity, &self.seed_file) {
            (true, Some(_)) => {
                super::exit_with_error(
                    2,
                    "chain.import_failed",
                    format_args!("import-chain: --keep-identity runs on the configured node's own seed; leave out --seed-file"),
                );
            }
            (false, None) => {
                super::exit_with_error(
                    2,
                    "chain.import_failed",
                    format_args!("import-chain: a node with a new identity needs --seed-file; --keep-identity runs as the configured node instead"),
                );
            }
            _ => {}
        }
        if self.keep_identity {
            if let Err(err) = crate::seed::path(configured) {
                super::exit_with_error(
                    2,
                    "chain.import_failed",
                    format_args!("import-chain: --keep-identity: {err:#}"),
                );
            }
        } else {
            let seed = match crate::seed::path(&config) {
                Ok(path) => path,
                Err(err) => super::exit_with_error(
                    2,
                    "chain.import_failed",
                    format_args!("import-chain: {err:#}"),
                ),
            };
            let mut source_config = configured.clone();
            source_config.crosslink.seed_file = Some(seed.clone());
            if let Err(err) = crate::seed::path(&source_config) {
                super::exit_with_error(
                    2,
                    "chain.import_failed",
                    format_args!("import-chain: {err:#}"),
                );
            }
            if !matches!(std::fs::symlink_metadata(&seed), Err(err) if err.kind() == std::io::ErrorKind::NotFound) {
                super::exit_with_error(
                    2,
                    "chain.import_failed",
                    format_args!("import-chain: seed destination {} must be absent and accessible", seed.display()),
                );
            }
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
                     node's identity, use --keep-identity rather than copying its seed in.",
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
            if let Err(why) = self.keep_identity() {
                super::exit_with_error(
                    2,
                    "chain.import_failed",
                    format_args!("import-chain: --keep-identity: {why}."),
                );
            }
            tracing::info!("import-chain: running as the configured node, on its seed and tenderlink WAL in place");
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
        // The configured seed, found while the state is still the configured one: its default
        // place holds only for the default state directory. `run` reports a seed it cannot find.
        let configured_seed = crate::seed::path(&config).ok();
        config.state.cache_dir = self.target(&config.state.cache_dir);
        config.crosslink.seed_file = if self.keep_identity { configured_seed } else { self.seed_file.clone() };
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
