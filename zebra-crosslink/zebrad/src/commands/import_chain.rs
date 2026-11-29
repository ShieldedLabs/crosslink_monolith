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
/// The node keeps running afterwards.
///
/// A new node requires an unused --data-dir (or --seed-file). --keep-identity reuses the
/// configured node's complete durable store, including its signing history, without copying it.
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

    /// Seed path for a fresh identity; its parent defaults to the new data directory.
    #[clap(long, required_unless_present_any = ["keep_identity", "data_dir"], conflicts_with = "keep_identity")]
    seed_file: Option<PathBuf>,

    /// Empty durable directory for a fresh identity, outside both chain caches.
    #[clap(long, conflicts_with = "keep_identity")]
    data_dir: Option<PathBuf>,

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
        help = "reuse the configured node's complete data_dir and seed, including signing history. \
                Stop and migrate that node first. Do not copy only its seed into another data_dir"
    )]
    keep_identity: bool,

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
    #[allow(clippy::print_stderr)]
    fn run(&self) {
        // `override_config` has already pointed the state at the target.
        let config = APPLICATION.config();
        let target = config.state.cache_dir.clone();
        let seed = match crate::seed::path(&config) {
            Ok(path) => path,
            Err(err) => { eprintln!("import-chain: {err:#}"); std::process::exit(2); }
        };
        let mut source_config = CONFIGURED_NODE.get().expect("override_config runs before run").clone();
        source_config.crosslink.seed_file = Some(seed.clone());
        if let Err(err) = crate::seed::path(&source_config) {
            eprintln!("import-chain: {err:#}");
            std::process::exit(2);
        }
        if !self.keep_identity && !matches!(std::fs::symlink_metadata(&seed), Err(err) if err.kind() == std::io::ErrorKind::NotFound) {
            eprintln!("import-chain: seed destination {} must be absent and accessible", seed.display());
            std::process::exit(2);
        }
        if !self.keep_identity {
            let data = config.state.data_dir.as_ref().expect("data directory resolved");
            let unused = match std::fs::read_dir(data) {
                Ok(mut entries) => entries.next().is_none(),
                Err(error) => error.kind() == std::io::ErrorKind::NotFound,
            };
            if !unused {
                eprintln!("import-chain: a fresh identity requires an empty, accessible data directory");
                std::process::exit(2);
            }
        }
        let occupied =
            std::fs::read_dir(&target).map_or(false, |mut entries| entries.next().is_some());
        if occupied {
            eprintln!(
                "import-chain: {} is not empty. A chain prefix is imported into a new state; \
                 delete it or choose another directory with --cache-dir. To keep the configured \
                 node's identity, use --keep-identity rather than copying its secret.seed in.",
                target.display(),
            );
            std::process::exit(2);
        }
        if self.keep_identity {
            let source = CONFIGURED_NODE.get().expect("configured node recorded");
            let migrated = zebra_state::durable::path(&source.state, &source.network.network)
                .is_some_and(|path| path.join("CURRENT").is_file());
            let no_legacy_seed = matches!(std::fs::symlink_metadata(crate::seed::legacy_path(source)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound);
            if !migrated || !seed.is_file() || !no_legacy_seed {
                eprintln!("import-chain: --keep-identity requires an existing, migrated durable identity; run migrate-data with the original configuration first");
                std::process::exit(2);
            }
            if source.state.state_database_in_use(&source.network.network) {
                eprintln!("import-chain: stop the configured node before reusing its durable store");
                std::process::exit(2);
            }
            tracing::info!("import-chain: reusing the configured node's durable identity and signing history");
        }
        tracing::info!("import-chain: building a new state at {}", target.display());

        *zebra_crosslink::chain_prefix::CHAIN_IMPORT.lock().unwrap() =
            Some(zebra_crosslink::chain_prefix::ChainImport {
                path: self.input.clone(),
                trusted: self.trusted,
                height: self.height,
            });
        StartCmd::default().run();
    }
}

impl config::Override<ZebradConfig> for ImportChainCmd {
    fn override_config(&self, config: ZebradConfig) -> Result<ZebradConfig, FrameworkError> {
        let mut config = StartCmd::default().override_config(config)?;
        let _ = CONFIGURED_NODE.set(config.clone());
        config.state.cache_dir = self.target(&config.state.cache_dir);
        if !self.keep_identity {
            config.state.data_dir = self.data_dir.clone().or_else(|| self.seed_file.as_ref().and_then(|path| path.parent().map(Path::to_path_buf)));
            config.crosslink.seed_file = self.seed_file.clone();
            config.crosslink.explicit_bft_key_seed = None;
        }
        crate::seed::configure(&mut config).map_err(|err| std::io::Error::other(err.to_string()))?;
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
