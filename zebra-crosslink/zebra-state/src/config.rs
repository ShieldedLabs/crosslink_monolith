//! Cached state configuration for Zebra.

use std::{
    fmt,
    fs::{self, canonicalize, remove_dir_all, DirEntry, ReadDir},
    io::ErrorKind,
    path::{Path, PathBuf},
    time::Duration,
};

use semver::Version;
use serde::{Deserialize, Serialize};
use tokio::task::{spawn_blocking, JoinHandle};
use tracing::Span;

use zebra_chain::{block, common::default_cache_dir, parameters::Network};

use crate::{
    constants::{DATABASE_FORMAT_VERSION_FILE_NAME, STATE_DATABASE_KIND},
    service::finalized_state::restorable_db_versions,
    state_database_format_version_in_code, BoxError,
};
use zebra_chain::parameters::{SlashForkConfig, SlashForkSchedule};

use std::sync::Arc;

/// A wrapper for [`String`] which hides its contents from `Debug` output, so that secrets
/// are not written to logs by types that derive `Debug`.
///
/// Serialization is unaffected, so the value still round-trips through the config file. Use
/// [`RedactedString::as_str()`] to reach the contents deliberately.
#[derive(Clone, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(transparent)]
pub struct RedactedString(String);

impl fmt::Debug for RedactedString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad("[REDACTED]")
    }
}

impl RedactedString {
    /// Return the wrapped string, which exposes its sensitive contents.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<S> From<S> for RedactedString
where
    S: Into<String>,
{
    fn from(value: S) -> Self {
        Self(value.into())
    }
}

/// Configuration for the state service.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    /// The root directory for storing cached block data.
    ///
    /// If you change this directory, you might also want to change `network.cache_dir`.
    ///
    /// This cache stores permanent blockchain state that can be replicated from
    /// the network, including the best chain, blocks, the UTXO set, and other indexes.
    /// Any state that can be rolled back is only stored in memory.
    ///
    /// Crosslink stores its wallet/default-finalizer seed separately (`seed_file`).
    /// Older releases stored `secret.seed` here: back it up and run `zebrad migrate-seed`
    /// before deleting a legacy cache. Chain data cannot recover lost private keys.
    ///
    /// The finalizer's BFT signing history (its D28 signing image) lives beside the seed, not
    /// here, so deleting this directory keeps it. Deleting chain data
    /// requires a re-sync.
    ///
    /// The default directory is platform dependent, based on
    /// [`dirs::cache_dir()`](https://docs.rs/dirs/3.0.1/dirs/fn.cache_dir.html):
    ///
    /// |Platform | Value                                           | Example                              |
    /// | ------- | ----------------------------------------------- | ------------------------------------ |
    /// | Linux   | `$XDG_CACHE_HOME/zebra` or `$HOME/.cache/zebra` | `/home/alice/.cache/zebra`           |
    /// | macOS   | `$HOME/Library/Caches/zebra`                    | `/Users/Alice/Library/Caches/zebra`  |
    /// | Windows | `{FOLDERID_LocalAppData}\zebra`                 | `C:\Users\Alice\AppData\Local\zebra` |
    /// | Other   | `std::env::current_dir()/cache/zebra`           | `/cache/zebra`                       |
    ///
    /// # Security
    ///
    /// If you are running Zebra with elevated permissions ("root"), create the
    /// directory for this file before running Zebra, and make sure the Zebra user
    /// account has exclusive access to that directory, and other users can't modify
    /// its parent directories.
    ///
    /// # Implementation Details
    ///
    /// Each state format version and network has a separate state.
    /// These states are stored in `state/vN/mainnet` and `state/vN/testnet` subdirectories,
    /// underneath the `cache_dir` path, where `N` is the state format version.
    ///
    /// When Zebra's state format changes, it creates a new state subdirectory for that version,
    /// and re-syncs from genesis.
    ///
    /// Old state versions are automatically deleted at startup. You can also manually delete old
    /// state versions.
    pub cache_dir: PathBuf,

    /// Whether to use an ephemeral database.
    ///
    /// Ephemeral databases are stored in a temporary directory created using [`tempfile::tempdir()`].
    /// They are deleted when Zebra exits successfully.
    /// (If Zebra panics or crashes, the ephemeral database won't be deleted.)
    ///
    /// Set to `false` by default. If this is set to `true`, [`cache_dir`] is ignored.
    ///
    /// Ephemeral directories are created in the [`std::env::temp_dir()`].
    /// Zebra names each directory after the state version and network, for example: `zebra-state-v21-mainnet-XnyGnE`.
    ///
    /// [`cache_dir`]: struct.Config.html#structfield.cache_dir
    pub ephemeral: bool,

    /// Whether to cache non-finalized blocks on disk to be restored when Zebra restarts.
    ///
    /// Set to `true` by default. If this is set to `false`, Zebra will irrecoverably drop
    /// non-finalized blocks when the process exits and will have to re-download them from
    /// the network when it restarts, if those blocks are still available in the network.
    ///
    /// Note: The non-finalized state will be written to a backup cache once per 5 seconds at most.
    ///       If blocks are added to the non-finalized state more frequently, the backup may not reflect
    ///       Zebra's last non-finalized state before it shut down.
    pub should_backup_non_finalized_state: bool,

    /// Whether to delete the old database directories when present.
    ///
    /// Set to `true` by default. If this is set to `false`,
    /// no check for old database versions will be made and nothing will be
    /// deleted.
    pub delete_old_database: bool,

    // Debug configs
    //
    /// Commit blocks to the finalized state up to this height, then exit Zebra.
    ///
    /// Set to `None` by default: Zebra continues syncing indefinitely.
    pub debug_stop_at_height: Option<u32>,

    /// While Zebra is running, check state validity this often.
    ///
    /// Set to `None` by default: Zebra only checks state format validity on startup and shutdown.
    #[serde(with = "humantime_serde")]
    pub debug_validity_check_interval: Option<Duration>,

    /// If true, skip spawning the non-finalized state backup task and instead write
    /// the non-finalized state to the backup directory synchronously before each update
    /// to the latest chain tip or non-finalized state channels.
    ///
    /// Set to `false` by default. When `true`, the non-finalized state is still restored
    /// from the backup directory on startup, but updates are written synchronously on every
    /// block commit rather than asynchronously every 5 seconds.
    ///
    /// This is intended for testing scenarios where blocks are committed rapidly and the
    /// async backup task may not flush all blocks before shutdown.
    pub debug_skip_non_finalized_state_backup_task: bool,

    // Elasticsearch configs
    //
    #[cfg(feature = "elasticsearch")]
    /// The elasticsearch database url.
    pub elasticsearch_url: String,

    #[cfg(feature = "elasticsearch")]
    /// The elasticsearch database username.
    pub elasticsearch_username: String,

    #[cfg(feature = "elasticsearch")]
    /// The elasticsearch database password.
    pub elasticsearch_password: RedactedString,

    /// New Networking
    /// Seed string the node derives its network identity from. `None` means generate one.
    pub network_identity_seed_string: Option<String>,
    /// UDP port this node listens on for the crosslink peer protocol.
    pub network_local_port: u16,
    /// Addresses of peers to connect to on startup.
    pub network_initial_peers: Vec<String>,
    /// Dial only `network_initial_peers`, for both protocols: addresses learned from peers, and
    /// hole-punch requests, are not dialled. Peers may still dial us. For fixed test topologies,
    /// and for a node kept behind its own relays.
    ///
    /// A finalizer set this way must list at least one other finalizer: tenderlink passes live
    /// votes only between finalizers, so one whose every path to the others runs through
    /// non-finalizers cannot vote, and can stall BFT if the rest are short of a quorum.
    pub network_connect_only: bool,
    /// Maximum distinct STP endpoints cached for BFT discovery. Zero disables this cache.
    pub network_max_bft_addresses: usize,
    /// Maximum inbound STP sessions. Defaults to 64. Peers in one IPv4 /16 or IPv6 /32 share an
    /// eighth of them, and half are kept for finalizers over other peers.
    pub network_max_stp_inbound_connections: usize,
    /// Maximum outbound STP sessions, including pending local dials. Defaults to 32. They are
    /// shared out as the inbound ones are.
    pub network_max_stp_outbound_connections: usize,
    /// Aggregate STP upload pacing for DATA packets, in packets per second. ACKs, handshakes,
    /// and other transport control packets are exempt. Defaults to 10,000.
    pub network_stp_upload_pps: Option<u64>,
    /// Aggregate STP download target for DATA packets, in packets per second. Packets above
    /// the target still arrive and are delivered, with congestion feedback to the sender. Defaults to 10,000.
    pub network_stp_download_pps: Option<u64>,

    /// Maximum serialized PoW block payload bytes retained for peer responses (default 32 MiB).
    /// Reused blocks receive a second chance before eviction. Metadata, spare allocation
    /// capacity, and outgoing response buffers are not counted. Zero disables this cache;
    /// blocks larger than the budget are still served, without being cached.
    pub network_serialized_block_cache_bytes: usize,

    /// Upload cap for the crosslink peer protocol, in message bytes per second over all peers.
    /// Blocks, BFT decisions and transaction bodies wait for it; votes, statuses and requests
    /// always go but count against it. STP's packet overhead is on top. Zero means no cap.
    pub network_max_upload_bytes_per_second: u64,

    /// Download cap for the crosslink peer protocol, in message bytes per second over all peers.
    /// Everything that arrives counts; while over it the node asks for no blocks, BFT decisions
    /// or transaction bodies, so the answers already asked for can overshoot it briefly. Peers'
    /// votes and statuses still arrive. STP's packet overhead is on top. Zero means no cap.
    pub network_max_download_bytes_per_second: u64,

    /// Lite checkpoint: the synced chain must contain `hash` at `height`
    /// see `new_network/checkpoint.rs`
    /// defaults to the featurenet's [`featurenet_checkpoint`], which applies only on the
    /// featurenet (see [`Config::network_checkpoint_for`])
    /// disable by specifying `height = 0` with `hash = ""` (exactly that pair)
    #[serde(with = "network_checkpoint_toml")]
    pub network_checkpoint: Option<NetworkCheckpoint>,

    /// Absolute path to this node's 32-byte wallet/default-finalizer seed. Must be outside
    /// `cache_dir`. Unset: `secret.seed` in the chain's directory under the local data directory.
    pub seed_file: Option<PathBuf>,

    /// BFT's public address, e.g. "/ip4/127.0.0.1/udp/24834/quic-v1" if testing internally, or
    /// the public IP address if using externally. BFT runs over the node's own connections and
    /// port; only the IP of this address is used. Unset: the node's public IP, looked up.
    pub bft_public_address: Option<String>,

    /// Development only: derive the finalizer key from this 32-byte secret, written as 64 hex
    /// characters, instead of from the seed (`seed_file`).
    pub explicit_bft_key_secret: Option<RedactedString>,

    /// Development only: the intent counter an earlier grind found for the secret the finalizer
    /// key derives from, on this chain. Used when its candidate passes the stamp; otherwise, and
    /// when unset, the node grinds the intent secret (under a second). The node logs which
    /// counter it took (`finalizer.intent_counter`).
    ///
    /// The finalizer's identity, and so its address, depends on the counter. A counter other
    /// than the first that passes (one copied from another secret or chain that happens to pass)
    /// gives an identity a grind from the seed never finds again, so changing or removing this
    /// option changes the identity, and stake bonded to the old address is orphaned there.
    pub explicit_bft_intent_counter: Option<u64>,

    /// How BFT sends a proposal's body: "inline" in its frame, "outlined" as a header that peers
    /// fetch the body for, or "merkle:<leaf_bytes>" as shards of that many bytes, 32768 to
    /// 1048576. Defaults to "inline". An inline node ignores outlined and Merkle proposals, so
    /// every finalizer must use the same mode.
    pub bft_payload_mode: String,

    /// User-led slashfork rules, as supplied in the config file. These are merged with
    /// [`zebra_chain::parameters::slashfork::shipped_slashforks`] and validated by building a
    /// [`SlashForkSchedule`] into `slashfork_schedule`; after loading, this holds the canonical,
    /// merged list. `terminated_finalizers` takes each finalizer's identity as 64 hex characters.
    pub slashforks: Vec<SlashForkConfig>,

    /// Ignore the slashfork rules shipped in the executable and use only `slashforks`. Lets a
    /// testnet operator specify the entire slashfork schedule manually instead of inheriting the
    /// built-in (mainnet) assumed past.
    pub disable_shipped_slashforks: bool,

    /// Slashfork rules for this network. Not read from the config file; built from `slashforks`
    /// and `disable_shipped_slashforks` by the caller.
    #[serde(skip)]
    pub slashfork_schedule: Arc<SlashForkSchedule>,
}

/// Lite checkpoint pin: `(height, hash)`. `None` means disabled.
pub type NetworkCheckpoint = (u32, block::Hash);

/// The built-in lite checkpoint: a featurenet block, the default for `network_checkpoint`.
pub fn featurenet_checkpoint() -> NetworkCheckpoint {
    (125202, "000055cc297557ecec82269320a987d4431a16e05e6f86878c9ef90028eda120".parse().expect("valid checkpoint hash"))
}

// the on-disk shape; `height = 0, hash = ""` (exactly that pair) means disabled.
// `hash` is hex, display order. anything else invalid rejects the whole config.
pub(crate) mod network_checkpoint_toml {
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Deserialize, Serialize)]
    #[serde(deny_unknown_fields)]
    struct Toml {
        height: u32,
        hash: String,
    }

    pub fn serialize<S: Serializer>(v: &Option<super::NetworkCheckpoint>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            None => Toml { height: 0, hash: String::new() },
            Some((height, hash)) => Toml { height: *height, hash: hash.to_string() },
        }.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<super::NetworkCheckpoint>, D::Error> {
        let t = Toml::deserialize(d)?;
        match (t.height, t.hash.as_str()) {
            (0, "") => Ok(None),
            (0, _) => Err(D::Error::custom("network_checkpoint: height 0 means disabled and requires hash = \"\"")),
            (_, "") => Err(D::Error::custom("network_checkpoint: empty hash means disabled and requires height = 0")),
            (height, hash) => Ok(Some((
                height,
                hash.parse().map_err(|err| D::Error::custom(format!("network_checkpoint: bad hash {hash:?}: {err:?}")))?,
            ))),
        }
    }
}

fn gen_temp_path(prefix: &str) -> PathBuf {
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir()
        .expect("temporary directory is created successfully")
        .keep()
}

impl Config {
    /// The lite checkpoint to enforce on `network`. The built-in [`featurenet_checkpoint`] names
    /// a featurenet block, so it can only hold there: on any other network it is ignored, or no
    /// peer could prove it holds the block and nothing would be downloaded. A checkpoint set in
    /// the config applies on any network, and an explicit disable everywhere.
    pub fn network_checkpoint_for(&self, network: &Network) -> Option<NetworkCheckpoint> {
        use zebra_chain::parameters::constants::magics;
        match self.network_checkpoint {
            Some(checkpoint) if checkpoint == featurenet_checkpoint() && network.magic() != magics::CROSSLINK_FEATURENET => None,
            other => other,
        }
    }

    /// Whether another process, such as a running node, holds this state's database for
    /// `network` open. RocksDB takes the database's lock file before anything else when it opens
    /// one, so an open refused on the lock means a holder; any other refusal (this open names no
    /// column families), or no database at all, means none.
    pub fn state_database_in_use(&self, network: &Network) -> bool {
        if self.ephemeral {
            return false;
        }
        // RocksDB writes its info log beside the database as it opens one, which would rotate a
        // running node's log, so the probe's goes to a directory of its own.
        let log_dir = std::env::temp_dir().join(format!("zebra-state-lock-probe-{}", std::process::id()));
        let mut options = rocksdb::Options::default();
        options.set_db_log_dir(&log_dir);
        let current = state_database_format_version_in_code().major;
        let previous = crate::service::finalized_state::disk_format::upgrade::previous_reusable_major();
        let in_use = previous.into_iter().chain([current]).any(|version| {
            let path = self.db_path(STATE_DATABASE_KIND, version, network);
            path.exists() && rocksdb::DB::open(&options, path).is_err_and(|err| crate::constants::LOCK_FILE_ERROR.is_match(&err.to_string()))
        });
        let _ = std::fs::remove_dir_all(&log_dir);
        in_use
    }

    /// Returns the path for the database, based on the kind, major version and network.
    /// Each incompatible database format or network gets its own unique path.
    pub fn db_path(
        &self,
        db_kind: impl AsRef<str>,
        major_version: u64,
        network: &Network,
    ) -> PathBuf {
        let db_kind = db_kind.as_ref();
        let major_version = format!("v{major_version}");
        let net_dir = network.lowercase_name();

        if self.ephemeral {
            gen_temp_path(&format!("zebra-{db_kind}-{major_version}-{net_dir}-"))
        } else {
            self.cache_dir
                .join(db_kind)
                .join(major_version)
                .join(net_dir)
        }
    }

    /// Returns the path for the non-finalized state backup directory, based on the network.
    /// Non-finalized state backup files are encoded in the network protocol format and remain
    /// valid across db format upgrades.
    pub fn non_finalized_state_backup_dir(&self, network: &Network) -> Option<PathBuf> {
        if self.ephemeral || !self.should_backup_non_finalized_state {
            // Ephemeral databases are intended to be irrecoverable across restarts and don't
            // require a backup for the non-finalized state.
            return None;
        }

        let net_dir = network.lowercase_name();
        Some(self.cache_dir.join("non_finalized_state").join(net_dir))
    }

    /// Returns the path for the database format minor/patch version file,
    /// based on the kind, major version and network.
    pub fn version_file_path(
        &self,
        db_kind: impl AsRef<str>,
        major_version: u64,
        network: &Network,
    ) -> PathBuf {
        let mut version_path = self.db_path(db_kind, major_version, network);

        version_path.push(DATABASE_FORMAT_VERSION_FILE_NAME);

        version_path
    }

    /// Returns a config for a temporary database that is deleted when it is dropped.
    pub fn ephemeral() -> Config {
        Config {
            ephemeral: true,
            ..Config::default()
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        let transport = tenderlink::transport::TransportLimits::default();
        Self {
            cache_dir: default_cache_dir(),
            ephemeral: false,
            should_backup_non_finalized_state: true,
            delete_old_database: true,
            debug_stop_at_height: None,
            debug_validity_check_interval: None,
            debug_skip_non_finalized_state_backup_task: false,
            #[cfg(feature = "elasticsearch")]
            elasticsearch_url: "https://localhost:9200".to_string(),
            #[cfg(feature = "elasticsearch")]
            elasticsearch_username: "elastic".to_string(),
            #[cfg(feature = "elasticsearch")]
            elasticsearch_password: RedactedString::default(),
            network_identity_seed_string: None,
            network_local_port: 0,
            network_initial_peers: Vec::new(),
            network_connect_only: false,
            network_max_bft_addresses: tenderlink::DEFAULT_MAX_BFT_ADDRESSES,
            network_max_stp_inbound_connections: transport.max_inbound_connections,
            network_max_stp_outbound_connections: transport.max_outbound_connections,
            network_stp_upload_pps: transport.rate_limits.out_total,
            network_stp_download_pps: transport.rate_limits.in_total,
            network_serialized_block_cache_bytes: 32 * 1024 * 1024,
            network_max_upload_bytes_per_second: 0,
            network_max_download_bytes_per_second: 0,
            network_checkpoint: Some(featurenet_checkpoint()),
            seed_file: None,
            bft_public_address: None,
            explicit_bft_key_secret: None,
            explicit_bft_intent_counter: None,
            bft_payload_mode: "inline".to_string(),
            slashforks: Vec::new(),
            disable_shipped_slashforks: false,
            slashfork_schedule: Default::default(),
        }
    }
}

impl Config {
    /// `explicit_bft_key_secret` as bytes.
    ///
    /// # Panics
    ///
    /// If `explicit_bft_key_secret` is set but is not 64 hex characters.
    pub fn bft_key_secret(&self) -> Option<[u8; 32]> {
        self.explicit_bft_key_secret.as_ref().map(|hex_secret| {
            let mut secret = [0u8; 32];
            hex::decode_to_slice(hex_secret.as_str(), &mut secret)
                .expect("state.explicit_bft_key_secret must be 64 hex characters");
            secret
        })
    }

    /// `bft_payload_mode` parsed, or why it does not parse.
    pub fn bft_payload_mode(&self) -> Result<tenderlink::d28::runtime::PayloadMode, String> {
        self.bft_payload_mode.parse().map_err(|err| format!("state.bft_payload_mode: {err}"))
    }
}

// Cleaning up old database versions
// TODO: put this in a different module?

/// Spawns a task that checks if there are old state database folders,
/// and deletes them from the filesystem.
///
/// See `check_and_delete_old_databases()` for details.
pub fn check_and_delete_old_state_databases(config: &Config, network: &Network) -> JoinHandle<()> {
    check_and_delete_old_databases(
        config,
        STATE_DATABASE_KIND,
        state_database_format_version_in_code().major,
        network,
    )
}

/// Spawns a task that checks if there are old database folders,
/// and deletes them from the filesystem.
///
/// Iterate over the files and directories in the databases folder and delete if:
/// - The `db_kind` directory exists.
/// - The entry in `db_kind` is a directory.
/// - The directory name has a prefix `v`.
/// - The directory name without the prefix can be parsed as an unsigned number.
/// - The parsed number is lower than the `major_version`.
///
/// The network is used to generate the path, then ignored.
/// If `config` is an ephemeral database, no databases are deleted.
///
/// # Panics
///
/// If the path doesn't match the expected `db_kind/major_version/network` format.
pub fn check_and_delete_old_databases(
    config: &Config,
    db_kind: impl AsRef<str>,
    major_version: u64,
    network: &Network,
) -> JoinHandle<()> {
    let current_span = Span::current();
    let config = config.clone();
    let db_kind = db_kind.as_ref().to_string();
    let network = network.clone();

    spawn_blocking(move || {
        current_span.in_scope(|| {
            delete_old_databases(config, db_kind, major_version, &network);
            info!("finished old database version cleanup task");
        })
    })
}

/// Check if there are old database folders and delete them from the filesystem.
///
/// See [`check_and_delete_old_databases`] for details.
fn delete_old_databases(config: Config, db_kind: String, major_version: u64, network: &Network) {
    if config.ephemeral || !config.delete_old_database {
        return;
    }

    info!(db_kind, "checking for old database versions");

    let restorable_db_versions = restorable_db_versions();

    let mut db_path = config.db_path(&db_kind, major_version, network);
    // Check and remove the network path.
    assert_eq!(
        db_path.file_name(),
        Some(network.lowercase_name().as_ref()),
        "unexpected database network path structure"
    );
    assert!(db_path.pop());

    // Check and remove the major version path, we'll iterate over them all below.
    assert_eq!(
        db_path.file_name(),
        Some(format!("v{major_version}").as_ref()),
        "unexpected database version path structure"
    );
    assert!(db_path.pop());

    // Check for the correct database kind to iterate within.
    assert_eq!(
        db_path.file_name(),
        Some(db_kind.as_ref()),
        "unexpected database kind path structure"
    );

    if let Some(db_kind_dir) = read_dir(&db_path) {
        for entry in db_kind_dir.flatten() {
            let deleted_db =
                check_and_delete_database(&config, major_version, &restorable_db_versions, &entry);

            if let Some(deleted_db) = deleted_db {
                info!(?deleted_db, "deleted outdated {db_kind} database directory");
            }
        }
    }
}

/// Return a `ReadDir` for `dir`, after checking that `dir` exists and can be read.
///
/// Returns `None` if any operation fails.
fn read_dir(dir: &Path) -> Option<ReadDir> {
    if dir.exists() {
        if let Ok(read_dir) = dir.read_dir() {
            return Some(read_dir);
        }
    }
    None
}

/// Check if `entry` is an old database directory, and delete it from the filesystem.
/// See [`check_and_delete_old_databases`] for details.
///
/// If the directory was deleted, returns its path.
fn check_and_delete_database(
    config: &Config,
    major_version: u64,
    restorable_db_versions: &[u64],
    entry: &DirEntry,
) -> Option<PathBuf> {
    let dir_name = parse_dir_name(entry)?;
    let dir_major_version = parse_major_version(&dir_name)?;

    if dir_major_version >= major_version {
        return None;
    }

    // Don't delete databases that can be reused.
    if restorable_db_versions
        .iter()
        .map(|v| v - 1)
        .any(|v| v == dir_major_version)
    {
        return None;
    }

    let outdated_path = entry.path();

    // # Correctness
    //
    // Check that the path we're about to delete is inside the cache directory.
    // If the user has symlinked the outdated state directory to a non-cache directory,
    // we don't want to delete it, because it might contain other files.
    //
    // We don't attempt to guard against malicious symlinks created by attackers
    // (TOCTOU attacks). Zebra should not be run with elevated privileges.
    let cache_path = canonicalize(&config.cache_dir).ok()?;
    let outdated_path = canonicalize(outdated_path).ok()?;

    if !outdated_path.starts_with(&cache_path) {
        info!(
            skipped_path = ?outdated_path,
            ?cache_path,
            "skipped cleanup of outdated state directory: state is outside cache directory",
        );

        return None;
    }

    remove_dir_all(&outdated_path).ok().map(|()| outdated_path)
}

/// Check if `entry` is a directory with a valid UTF-8 name.
/// (State directory names are guaranteed to be UTF-8.)
///
/// Returns `None` if any operation fails.
fn parse_dir_name(entry: &DirEntry) -> Option<String> {
    if let Ok(file_type) = entry.file_type() {
        if file_type.is_dir() {
            if let Ok(dir_name) = entry.file_name().into_string() {
                return Some(dir_name);
            }
        }
    }
    None
}

/// Parse the database major version number from `dir_name`.
///
/// Returns `None` if parsing fails, or the directory name is not in the expected format.
fn parse_major_version(dir_name: &str) -> Option<u64> {
    dir_name
        .strip_prefix('v')
        .and_then(|version| version.parse().ok())
}

// TODO: move these to the format upgrade module

/// Returns the full semantic version of the on-disk state database, based on its config and network.
pub fn state_database_format_version_on_disk(
    config: &Config,
    network: &Network,
) -> Result<Option<Version>, BoxError> {
    database_format_version_on_disk(
        config,
        STATE_DATABASE_KIND,
        state_database_format_version_in_code().major,
        network,
    )
}

/// Returns the full semantic version of the on-disk database, based on its config, kind, major version,
/// and network.
///
/// Typically, the version is read from a version text file.
///
/// If there is an existing on-disk database, but no version file,
/// returns `Ok(Some(major_version.0.0))`.
/// (This happens even if the database directory was just newly created.)
///
/// If there is no existing on-disk database, returns `Ok(None)`.
///
/// This is the format of the data on disk, the version
/// implemented by the running Zebra code can be different.
pub fn database_format_version_on_disk(
    config: &Config,
    db_kind: impl AsRef<str>,
    major_version: u64,
    network: &Network,
) -> Result<Option<Version>, BoxError> {
    let version_path = config.version_file_path(&db_kind, major_version, network);
    let db_path = config.db_path(db_kind, major_version, network);

    database_format_version_at_path(&version_path, &db_path, major_version)
}

/// Returns the full semantic version of the on-disk database at `version_path`.
///
/// See [`database_format_version_on_disk()`] for details.
pub(crate) fn database_format_version_at_path(
    version_path: &Path,
    db_path: &Path,
    major_version: u64,
) -> Result<Option<Version>, BoxError> {
    let disk_version_file = match fs::read_to_string(version_path) {
        Ok(version) => Some(version),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            // If the version file doesn't exist, don't guess the version yet.
            None
        }
        Err(e) => Err(e)?,
    };

    // The database has a version file on disk
    if let Some(version) = disk_version_file {
        return Ok(Some(
            version
                .parse()
                // Try to parse the previous format of the disk version file if it cannot be parsed as a `Version` directly.
                .or_else(|err| {
                    format!("{major_version}.{version}")
                        .parse()
                        .map_err(|err2| format!("failed to parse format version: {err}, {err2}"))
                })?,
        ));
    }

    // There's no version file on disk, so we need to guess the version
    // based on the database content
    match fs::metadata(db_path) {
        // But there is a database on disk, so it has the current major version with no upgrades.
        // If the database directory was just newly created, we also return this version.
        Ok(_metadata) => Ok(Some(Version::new(major_version, 0, 0))),

        // There's no version file and no database on disk, so it's a new database.
        // It will be created with the current version,
        // but temporarily return the default version above until the version file is written.
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),

        Err(e) => Err(e)?,
    }
}

// Hide this destructive method from the public API, except in tests.
#[allow(unused_imports)]
pub(crate) use hidden::{
    write_database_format_version_to_disk, write_state_database_format_version_to_disk,
};

pub(crate) mod hidden {
    #![allow(dead_code)]

    use zebra_chain::common::atomic_write;

    use super::*;

    /// Writes `changed_version` to the on-disk state database after the format is changed.
    /// (Or a new database is created.)
    ///
    /// See `write_database_format_version_to_disk()` for details.
    pub fn write_state_database_format_version_to_disk(
        config: &Config,
        changed_version: &Version,
        network: &Network,
    ) -> Result<(), BoxError> {
        write_database_format_version_to_disk(
            config,
            STATE_DATABASE_KIND,
            state_database_format_version_in_code().major,
            changed_version,
            network,
        )
    }

    /// Writes `changed_version` to the on-disk database after the format is changed.
    /// (Or a new database is created.)
    ///
    /// The database path is based on its kind, `major_version_in_code`, and network.
    ///
    /// # Correctness
    ///
    /// This should only be called:
    /// - after each format upgrade is complete,
    /// - when creating a new database, or
    /// - when an older Zebra version opens a newer database.
    ///
    /// # Concurrency
    ///
    /// This must only be called while RocksDB has an open database for `config`.
    /// Otherwise, multiple Zebra processes could write the version at the same time,
    /// corrupting the file.
    pub fn write_database_format_version_to_disk(
        config: &Config,
        db_kind: impl AsRef<str>,
        major_version_in_code: u64,
        changed_version: &Version,
        network: &Network,
    ) -> Result<(), BoxError> {
        // Write the version file atomically so the cache is not corrupted if Zebra shuts down or
        // crashes.
        atomic_write(
            config.version_file_path(db_kind, major_version_in_code, network),
            changed_version.to_string().as_bytes(),
        )??;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_lock_check_includes_the_database_being_upgraded() {
        const SOURCE: &str = "ZEBRA_TEST_LOCKED_SOURCE";
        let network = Network::Mainnet;
        if let Some(source) = std::env::var_os(SOURCE) {
            let config = Config { cache_dir: source.into(), ..Config::default() };
            assert!(config.state_database_in_use(&network));
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let config = Config { cache_dir: temp.path().to_owned(), ..Config::default() };
        // The database a first start on this format moves and upgrades, when the format in code
        // is a reusable major upgrade; otherwise the current format's own.
        let current = state_database_format_version_in_code().major;
        let major = crate::service::finalized_state::disk_format::upgrade::previous_reusable_major().unwrap_or(current);
        let path = config.db_path(STATE_DATABASE_KIND, major, &network);
        fs::create_dir_all(&path).unwrap();
        let old_db = rocksdb::DB::open_default(path).unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "config::tests::identity_lock_check_includes_the_database_being_upgraded"])
            .env(SOURCE, temp.path()).status().unwrap();
        assert!(status.success());
        drop(old_db);
        assert!(!config.state_database_in_use(&network));
    }

    #[test]
    fn redacted_string_hides_contents_from_debug() {
        let secret = RedactedString::from("hunter2");

        assert_eq!(format!("{secret:?}"), "[REDACTED]");
        assert_eq!(secret.as_str(), "hunter2");
    }

    #[cfg(feature = "elasticsearch")]
    #[test]
    fn config_debug_does_not_contain_elasticsearch_password() {
        let config = Config {
            elasticsearch_password: RedactedString::from("hunter2"),
            ..Config::default()
        };

        assert!(!format!("{config:?}").contains("hunter2"));
    }
}
