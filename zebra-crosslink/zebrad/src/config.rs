//! Zebrad Config
//!
//! See instructions in `commands.rs` to specify the path to your
//! application's configuration file and/or command-line options
//! for specifying it.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use zebra_rpc::config::mining::{default_miner_address, MinerAddressType};

use crate::components::With;

/// Namespace shared by the chain cache and the default durable seed location.
// A build uses the same chain name for both locations.
pub(crate) const CHAIN_DIRECTORY: &str = "crosslink_nightly_20261224"; // @Nightly
// pub(crate) const CHAIN_DIRECTORY: &str = "crosslink_featurenet_20261001"; // @Featurenet

/// Centralized, case-insensitive suffix-based deny-list to ban setting config fields with
/// environment variables if those config field names end with any of these suffixes.
const DENY_CONFIG_KEY_SUFFIX_LIST: [&str; 5] = [
    "password",
    "secret",
    "token",
    // Block raw cookies only if a field is literally named "cookie".
    // (Paths like cookie_dir are not affected.)
    "cookie",
    // Only raw private keys; paths like *_private_key_path are not affected.
    "private_key",
];

/// Returns true if a leaf key name should be considered sensitive and blocked
/// from environment variable overrides.
fn is_sensitive_leaf_key(leaf_key: &str) -> bool {
    let key = leaf_key.to_ascii_lowercase();
    DENY_CONFIG_KEY_SUFFIX_LIST
        .iter()
        .any(|deny_suffix| key.ends_with(deny_suffix))
}

/// Removes a Testnet and its parameters from the config if their magic is one that Crosslink's own
/// networks have had, and returns the names of the removed keys.
///
/// Such a table is an old release's copy of the network then built in. A node that kept it would
/// have rules of its own, or refuse a key that has since been deleted. A custom network has a magic
/// of its own, and Regtest has none in its config, so both keep their parameters.
fn ignore_old_network_table(raw_config: &mut config::Config) -> Option<String> {
    use config::ValueKind;

    let ValueKind::Table(root) = &mut raw_config.cache.kind else {
        return None;
    };
    let ValueKind::Table(network) = &mut root.get_mut("network")?.kind else {
        return None;
    };
    // `zebrad generate` writes the parameters in place of the network's name.
    let (table_key, table_name) = match &network.get("network")?.kind {
        ValueKind::String(name) if name == "Testnet" => {
            ("testnet_parameters", "network.network, network.testnet_parameters")
        }
        ValueKind::Table(_) => ("network", "network.network"),
        _ => return None,
    };
    let ValueKind::Table(parameters) = &network.get(table_key)?.kind else {
        return None;
    };
    let magic: Vec<u8> = parameters.get("network_magic")?.clone().try_deserialize().ok()?;
    if !matches!(magic[..], [b'C', b'N', b'i', _] | [b'C', b'l', b'T', _]) {
        return None;
    }

    let mut names: Vec<&str> = parameters.keys().map(String::as_str).collect();
    names.sort_unstable();
    let keys = format!("{table_name} ({})", names.join(", "));
    network.remove("network");
    network.remove("testnet_parameters");
    Some(keys)
}

/// Configuration for `zebrad`.
///
/// The `zebrad` config is a TOML-encoded version of this structure. The meaning
/// of each field is described in the documentation, although it may be necessary
/// to click through to the sub-structures for each section.
///
/// The path to the configuration file can also be specified with the `--config` flag when running Zebra.
///
/// The default path to the `zebrad` config is platform dependent, based on
/// [`dirs::preference_dir`](https://docs.rs/dirs/latest/dirs/fn.preference_dir.html):
///
/// | Platform | Value                                 | Example                                        |
/// | -------- | ------------------------------------- | ---------------------------------------------- |
/// | Linux    | `$XDG_CONFIG_HOME` or `$HOME/.config` | `/home/alice/.config/zebrad.toml`              |
/// | macOS    | `$HOME/Library/Preferences`           | `/Users/Alice/Library/Preferences/zebrad.toml` |
/// | Windows  | `{FOLDERID_RoamingAppData}`           | `C:\Users\Alice\AppData\Local\zebrad.toml`     |
#[derive(Clone, Default, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct ZebradConfig {
    /// Consensus configuration
    //
    // These configs use full paths to avoid a rustdoc link bug (#7048).
    pub consensus: zebra_consensus::config::Config,

    /// Metrics configuration
    pub metrics: crate::components::metrics::Config,

    /// Networking configuration
    pub network: zebra_network::config::Config,

    /// State configuration
    pub state: zebra_state::config::Config,

    /// Tracing configuration
    pub tracing: crate::components::tracing::Config,

    /// Sync configuration
    pub sync: crate::components::sync::Config,

    /// Mempool configuration
    pub mempool: crate::components::mempool::Config,

    /// Block notify configuration
    pub notify: crate::components::notify::Config,

    /// RPC configuration
    pub rpc: zebra_rpc::config::rpc::Config,

    /// Mining configuration
    pub mining: zebra_rpc::config::mining::Config,

    /// Health check HTTP server configuration.
    ///
    /// See the Zebra Book for details and examples:
    /// <https://zebra.zfnd.org/user/health.html>
    pub health: crate::components::health::Config,

    /// zcashd-compat mode configuration.
    pub zcashd_compat: crate::components::zcashd_compat::Config,

    /// The lightwallet_server gRPC endpoint for wallets.
    pub lightwalletd: crate::lightwalletd::Config,

    /// The node's STP endpoint for wallets: discovery, the visualizer feed and control calls.
    pub stp: crate::crosslink::StpConfig,

    /// Debug-only wall-clock dilation, for fast-forwarding a test network.
    ///
    /// Off unless `multiplier` is 2 or more. Every node on the network must
    /// carry identical settings; see [`zebra_debug_time`].
    pub debug_time_dilation: zebra_debug_time::Config,
}

/// The state cache directory a node runs with, given the `state.cache_dir` it is configured
/// with: this build's chain directory inside it. Loading a config applies it once, so a test
/// that builds a config in memory and hands it to a node reads that node's state through this.
pub fn chain_cache_dir(configured: &Path) -> PathBuf {
    configured.join(CHAIN_DIRECTORY)
}

impl ZebradConfig {
    /// Loads the configuration from the conventional sources.
    ///
    /// Configuration is loaded from three sources, in order of precedence:
    /// 1. Environment variables with `ZEBRA_` prefix (highest precedence)
    /// 2. TOML configuration file (if provided)
    /// 3. Hard-coded defaults (lowest precedence)
    ///
    /// Environment variables use the format `ZEBRA_SECTION__KEY` where:
    /// - `SECTION` is the configuration section (e.g., `network`, `rpc`)
    /// - `KEY` is the configuration key within that section
    /// - Double underscores (`__`) separate nested keys
    ///
    /// # Security
    ///
    /// Environment variables whose leaf key names end with sensitive suffixes (case-insensitive)
    /// will cause configuration loading to fail with an error: `password`, `secret`, `token`, `cookie`, `private_key`.
    /// This prevents both silent misconfigurations and process table exposure of sensitive values.
    ///
    /// See [`DENY_CONFIG_KEY_SUFFIX_LIST`] and [`is_sensitive_leaf_key()`] above
    ///
    /// # Examples
    /// - `ZEBRA_NETWORK__NETWORK=Testnet` sets `network.network = "Testnet"`
    /// - `ZEBRA_RPC__LISTEN_ADDR=127.0.0.1:8232` sets `rpc.listen_addr = "127.0.0.1:8232"`
    pub fn load(config_path: Option<PathBuf>) -> Result<Self, config::ConfigError> {
        Self::load_with_env(config_path, "ZEBRA")
    }

    /// Loads configuration using a caller-provided environment variable prefix.
    ///
    /// This allows callers that need multiple configs in the same process (e.g.,
    /// the `copy-state` command) to keep overrides separate. For example:
    /// - Source/base config uses `ZEBRA_...` env vars (default prefix)
    /// - Target config uses `ZEBRA_TARGET_...` env vars
    ///
    /// The nested key separator remains `__`, e.g., `ZEBRA_TARGET_STATE__CACHE_DIR`.
    pub fn load_with_env(
        config_path: Option<PathBuf>,
        env_prefix: &str,
    ) -> Result<Self, config::ConfigError> {
        // 1. Start with an empty `config::Config` builder (no pre-populated values).
        // We merge sources, then deserialize into `ZebradConfig`, which uses
        // `ZebradConfig::default()` wherever keys are missing.
        let mut builder = config::Config::builder();

        // 2. Add TOML configuration file as a source if provided
        if let Some(path) = config_path {
            builder = builder.add_source(
                config::File::from(path)
                    .format(config::FileFormat::Toml)
                    .required(true),
            );
        }

        // 3. Load from environment variables (with a sensitive-leaf deny-list)
        // Use the provided prefix and `__` as separator for nested keys.
        // We filter the raw environment first, then let config-rs parse types via try_parsing(true).
        let mut filtered_env: HashMap<String, String> = HashMap::new();
        let required_prefix = format!("{}_", env_prefix);
        for (key, value) in std::env::vars() {
            if let Some(without_prefix) = key.strip_prefix(&required_prefix) {
                // Check for sensitive keys on the stripped key.
                let parts: Vec<&str> = without_prefix.split("__").collect();
                if let Some(leaf) = parts.last() {
                    if is_sensitive_leaf_key(leaf) {
                        return Err(config::ConfigError::Message(format!(
                            "Environment variable '{}' contains sensitive key '{}' which cannot be overridden via environment variables. \
                             Use the configuration file instead to prevent process table exposure.",
                            key, leaf
                        )));
                    }
                }

                // When providing a `source` map, the keys should not have the prefix.
                filtered_env.insert(without_prefix.to_string(), value);
            }
        }

        // When using `source`, we provide a map of already-filtered and processed
        // keys, so we use a default `Environment` without a prefix.
        builder = builder.add_source(
            config::Environment::default()
                .separator("__")
                .try_parsing(true)
                // Only this key is split at commas.
                .list_separator(",")
                .with_list_parse_key("mempool.reject_shielded_pools")
                .source(Some(filtered_env)),
        );

        // Build the configuration
        let mut raw_config = builder.build()?;
        let ignored_network_keys = ignore_old_network_table(&mut raw_config);
        if raw_config.get_string("network.network").is_ok_and(|network| network == "Testnet")
            && raw_config.get::<config::Value>("network.testnet_parameters").is_err()
        {
            return Err(config::ConfigError::Message(format!(
                "the line `network = \"Testnet\"` in `[network]`, or the environment variable \
                 {env_prefix}_NETWORK__NETWORK, selects the public Zcash testnet, which is not a Crosslink \
                 network. Delete it, and this program runs the network it was built for, {CHAIN_DIRECTORY}"
            )));
        }

        // Deserialize into our struct, which will use defaults for any missing fields
        let mut config: Self = raw_config.clone().try_deserialize()?;

        // set crosslink testnet defaults based on whether they were *specified*, which is slightly
        // more precise than whether they are currently Some/None
        {
            let defaults = Self::crosslink_default();

            if let Err(config::ConfigError::NotFound(_)) = raw_config.get::<config::Value>("network.network") {
                config.network.network = defaults.network.network;
            }
            if let Some(keys) = ignored_network_keys {
                let _ = zebra_logging::write_diagnostic(
                    std::io::stderr(),
                    tracing::Level::WARN,
                    "config.old_network_ignored",
                    &format!(
                        "ignored these config keys and used the network this program was built for: {keys}. \
                         Delete them from the config file or the environment"
                    ),
                );
            }

            if let Err(config::ConfigError::NotFound(_)) = raw_config.get_array("network.initial_testnet_peers") {
                config.network.initial_testnet_peers = defaults.network.initial_testnet_peers;
            }
            if let Err(config::ConfigError::NotFound(_)) = raw_config.get_array("state.network_initial_peers") {
                config.state.network_initial_peers = defaults.state.network_initial_peers ;
            }

            if let Err(config::ConfigError::NotFound(_)) = raw_config.get_int("mempool.debug_enable_at_height") {
                config.mempool.debug_enable_at_height = defaults.mempool.debug_enable_at_height;
            }
            if let Err(config::ConfigError::NotFound(_)) = raw_config.get_string("mining.internal_miner") {
                config.mining.internal_miner = defaults.mining.internal_miner;
            }
            if let Err(config::ConfigError::NotFound(_)) = raw_config.get_string("rpc.listen_addr") {
                config.rpc.listen_addr = defaults.rpc.listen_addr;
            }
            if let Err(config::ConfigError::NotFound(_)) = raw_config.get_bool("rpc.enable_cookie_auth") {
                config.rpc.enable_cookie_auth = defaults.rpc.enable_cookie_auth;
            }
        }

        // Namespace the cache directory at load time. This is a transformation applied on
        // top of whatever cache_dir is in effect (the default *or* a user-specified one),
        // not a default value, so it is deliberately NOT serialized by `crosslink_default`
        // / `generate` — load always appends it, which keeps generate-then-load equivalent
        // to running with no config file.
        // Nightly builds keep their chain apart from the featurenet's: a build uses either every
        // @Nightly line or every @Featurenet line.
        config.state.cache_dir = chain_cache_dir(&config.state.cache_dir);

        config.resolve_slashforks();

        // Install the debug clock before anything reads it. Every command loads its
        // config through here, so this is the one place it can be done once.
        zebra_debug_time::install(&config.debug_time_dilation);
        if zebra_debug_time::is_active() {
            let cfg = &config.debug_time_dilation;
            let _ = zebra_logging::write_diagnostic(
                std::io::stderr(),
                tracing::Level::WARN,
                "config.time_dilation",
                &format!(
                    "DEBUG TIME DILATION: {}x from unix time {} -- apparent time is now {}",
                    cfg.multiplier,
                    cfg.start_unix_time,
                    zebra_debug_time::now(),
                ),
            );
        }

        // if let zcash_protocol::consensus::Network::TestNetwork(_) = config.network.network
        Ok(config)
    }

    /// Merges the configured slashforks with the ones shipped in the executable, validates
    /// them, and stores the canonical (sorted, deduplicated) list back, as well as the
    /// schedule in `state`, which every command that opens the state or runs BFT reads.
    /// This is the one place the schedule is built, so the state service, BFT and
    /// `export-chain` cannot apply different rules.
    ///
    /// Building the schedule panics on conflicting/interleaving rules, so a bad config is
    /// rejected at load time.
    pub fn resolve_slashforks(&mut self) {
        use zebra_chain::parameters::SlashForkSchedule;

        let schedule = SlashForkSchedule::new(self.state.slashforks.clone());
        self.state.slashforks = schedule.rules().to_vec();
        self.state.slashfork_schedule = std::sync::Arc::new(schedule);
    }

    /// Config used by the crosslink testnet: known peers, a local RPC, and the internal miner off.
    pub fn crosslink_default() -> Self {
        use zebra_chain::{
            block::Height,
            parameters::{constants::magics, subsidy::FundingStreamReceiver, testnet},
        };

        Self {
            state: zebra_state::config::Config {
                // Nightly builds reach the nightly nodes and use the nightly network magic below: a
                // build uses either every @Nightly line or every @Featurenet line.
                network_initial_peers: vec![
                    "[::ffff:95.179.185.109]:12001:-fCmrBqp:DdOxtSCY__TI7WNJ3V_ze4rnfN8-OnLUyNv0sr4lWX4".to_owned(), // @Nightly
                    "[::ffff:45.76.22.55]:12001:-fCmrBqp:taY1CD7BYSY2Em2VihflUG1ouHpSK9ckAzi_6S-A-08".to_owned(), // @Nightly
                    "[::ffff:167.179.76.133]:12001:-fCmrBqp:rzACOFvNGn7uq1CSyADDVQJuWMOG9h670Jhg_U3vLGM".to_owned(), // @Nightly
                    // "[::ffff:45.63.75.9]:12001:-fCmrBqp:-w4ArAa4esTUBjgig6xIQJ4N8DlwL5aufGMcDPGzPE4".to_owned(), // @Featurenet
                    // "[::ffff:70.34.220.94]:12001:-fCmrBqp:CgjQzIjxFknQOJfxKP4H5adl3uzGfAN1D0219Q3JSyw".to_owned(), // @Featurenet
                    // "[::ffff:64.177.44.176]:12001:-fCmrBqp:jY7963HX-GzMkOhi1c7kxmeKXC4juGhwY2l4NlQheBs".to_owned(), // @Featurenet
                ],
                ..Default::default()
            },

            network: zebra_network::config::Config {
                initial_testnet_peers: {
                    let mut peers = indexmap::IndexSet::new();
                    peers.insert("95.179.185.109:8233".to_owned()); // @Nightly
                    peers.insert("45.76.22.55:8233".to_owned()); // @Nightly
                    peers.insert("167.179.76.133:8233".to_owned()); // @Nightly
                    // peers.insert("45.63.75.9:8233".to_owned()); // @Featurenet
                    // peers.insert("70.34.220.94:8233".to_owned()); // @Featurenet
                    // peers.insert("64.177.44.176:8233".to_owned()); // @Featurenet
                    peers
                },

                network: testnet::Parameters::build()
                    // .with_network_name("Crosslink_Nightly_0")
                    .with_network_magic(magics::CROSSLINK_NIGHTLYNET) // @Nightly
                    // .with_network_magic(magics::CROSSLINK_FEATURENET) // @Featurenet
                    .expect("Crosslink testnet magic is not a reserved value")
                    .with_slow_start_interval(Height(0))
                    .with_genesis_hash("05a60a92d99d85997cce3b87616c089f6124d7342af37106edc76126334a2c38")
                    .expect("Crosslink testnet genesis hash is well-formed")
                    .clear_checkpoints()
                    .expect("Crosslink genesis-only checkpoint list is valid")
                    .with_funding_streams(vec![testnet::ConfiguredFundingStreams {
                        height_range: Some(Height(1)..Height(99_999_999)),
                        recipients: Some(vec![
                            // The shares are those of Mainnet's two lockboxes. Here each goes to a
                            // Shielded Labs test address, so that developers can spend it. The
                            // receiver only selects a stream that pays an address: the
                            // organisation it names has no part in this network.
                            testnet::ConfiguredFundingStreamRecipient {
                                receiver: FundingStreamReceiver::Ecc,
                                numerator: 12,
                                addresses: Some(vec!["tmNGjc7LeMadZawmuUJhCPfWb3k19EvpMBy".to_string()]),
                            },
                            testnet::ConfiguredFundingStreamRecipient {
                                receiver: FundingStreamReceiver::MajorGrants,
                                numerator: 8,
                                addresses: Some(vec!["tmB55gaBchs8a1EgEz65Gw333KLp9reCDCq".to_string()]),
                            },
                        ]),
                    }])
                .to_network()
                .expect("Crosslink testnet parameters are valid"),

                ..Default::default()
            },

            rpc: zebra_rpc::config::rpc::Config {
                listen_addr: Some("127.0.0.1:8232".parse().unwrap()),
                enable_cookie_auth: true,
                ..Default::default()
            },

            mempool: crate::components::mempool::Config {
                debug_enable_at_height: Some(0),
                ..Default::default()
            },

            mining: zebra_rpc::config::mining::Config {
                internal_miner: false,
                ..Default::default()
            },

            ..Default::default()
        }
    }
}

impl With<MinerAddressType> for ZebradConfig {
    fn with(mut self, miner_address_type: MinerAddressType) -> Self {
        self.mining.miner_address = Some(
            default_miner_address(self.network.network.kind(), &miner_address_type)
                .parse()
                .expect("valid hard-coded address"),
        );

        self
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{chain_cache_dir, CHAIN_DIRECTORY};

    fn pushed(configured: &Path) -> PathBuf {
        let mut dir = configured.to_path_buf();
        dir.push(CHAIN_DIRECTORY);
        dir
    }

    /// The directory a node runs with is the configured one with the chain directory pushed on,
    /// byte for byte, for the default cache directory and for one a user gives.
    #[test]
    fn chain_cache_dir_is_the_configured_dir_with_the_chain_directory() {
        for configured in [
            zebra_chain::common::default_cache_dir(),
            PathBuf::from("/srv/zebra cache"),
            PathBuf::from("relative/cache"),
        ] {
            let resolved = chain_cache_dir(&configured);
            assert_eq!(resolved.as_os_str(), pushed(&configured).as_os_str());
            assert_eq!(resolved.parent(), Some(configured.as_path()));
        }
    }

    /// As `chain_cache_dir_is_the_configured_dir_with_the_chain_directory`, for a directory that
    /// already ends in the chain directory: it is pushed on again, so a config is resolved once,
    /// when it is loaded, and never twice.
    #[test]
    fn chain_cache_dir_is_the_configured_dir_with_the_chain_directory_control() {
        let configured = chain_cache_dir(Path::new("/srv/zebra"));
        let twice = chain_cache_dir(&configured);
        assert_eq!(twice.as_os_str(), pushed(&configured).as_os_str());
        assert_ne!(twice, configured);
    }
}
