//! Constants that impact state behaviour.

use lazy_static::lazy_static;
use regex::Regex;
use semver::Version;

// For doc comment links
#[allow(unused_imports)]
use crate::{
    config::{self, Config},
    constants,
};

pub use zebra_chain::transparent::MIN_TRANSPARENT_COINBASE_MATURITY;

/// The maximum chain reorganisation height; it bounds the length of the best
/// non-finalized chain. The value lives in `zebra-chain` so tooling (e.g.
/// `zebra-checkpoints`) can use it without depending on `zebra-state`.
/// Finalizer commission: each bond's share of the block reward is split, one part in
/// `FINALIZER_COMMISSION_DIVISOR` (rounded down) going to the bond's target finalizer's
/// reward bank and the rest to the bond.
pub const FINALIZER_COMMISSION_DIVISOR: u64 = 10;

/// The maximum chain reorganisation height.
///
/// This threshold determines the maximum length of the best non-finalized chain.
/// Larger reorganisations would allow double-spends of coinbase transactions.
///
/// This threshold uses the relevant chain for the block being verified by the
/// non-finalized state.
///
/// For the best chain, coinbase spends are only allowed from blocks at or below
/// the finalized tip. For other chains, coinbase spends can use outputs from
/// early non-finalized blocks, or finalized blocks. But if that chain becomes
/// the best chain, all non-finalized blocks past the [`MAX_BLOCK_REORG_HEIGHT`]
/// will be finalized. This includes all mature coinbase outputs.
//
// TODO: change to HeightDiff
// pub const MAX_BLOCK_REORG_HEIGHT: u32 = MIN_TRANSPARENT_COINBASE_MATURITY - 1;
// Note(Sam): Because of Judah's change to MIN_TRANSPARENT_COINBASE_MATURITY we have to change this to be a manual constant.
//          ---->     pub const MIN_TRANSPARENT_COINBASE_MATURITY: u32 = 2; // @TODO(JUDAH): This is hardcoded so we can spend coinbase transactions before they mature. This is very temporary!
// Defined in zcash_protocol, so the Crosslink bootstrap heights are checked against the same value.
pub use zcash_protocol::consensus::MAX_BLOCK_REORG_HEIGHT;

/// The directory name used to distinguish the state database from Zebra's other databases or flat files.
pub const STATE_DATABASE_KIND: &str = "state";

/// The database format major version, incremented each time the on-disk database format has a
/// breaking data format change.
///
/// Breaking changes include:
/// - deleting a column family, or
/// - changing a column family's data format in an incompatible way.
///
/// Breaking changes become minor version changes if:
/// - we previously added compatibility code, and
/// - it's available in all supported Zebra versions.
///
/// Instead of using this constant directly, use [`constants::state_database_format_version_in_code()`]
/// or [`config::database_format_version_on_disk()`] to get the full semantic format version.
const DATABASE_FORMAT_VERSION: u64 = 41;

/// The database format minor version, incremented each time the on-disk database format has a
/// significant data format change.
///
/// Significant changes include:
/// - adding new column families,
/// - changing the format of a column family in a compatible way, or
/// - breaking changes with compatibility code in all supported Zebra versions.
///
/// Version history:
/// - 41.0.0: the staking pool's rows replace stored bond and bank amounts. Adds the `staking_pool`,
///   `staking_pool_bond_by_key` and `staking_pool_fin_by_key` column families and removes
///   `finalizer_reward_by_key`. An active bond's `bond_by_key` amount is its deposit, and an
///   unbonding bond's is the value its unbond fixed. No compatibility code: the node starts a new
///   database under `v41`.
/// - 40.0.0: a `bft_block_by_height` row has the digest of the parent's signatures. The fat pointers in
///   `bft_fat_pointer_by_height` and `block_header_by_height` rows are 60 bytes, the vote and the
///   signers. Adds the `certificate_signatures` column family, which has all signatures, and removes
///   `bft_block_without_signatures_by_height` and `bft_fat_pointer_without_signatures_by_height`. No
///   compatibility code: the node starts a new database under `v40`.
/// - 39.0.0: `bond_by_key` holds live bonds only: a withdrawal or a burn deletes the bond's row. Every
///   row stores the bond's txid. No compatibility code: the node starts a new database under `v39`.
/// - 38.0.0: a stored finalizer reward conversion names the finalizer's last conversion. Adds the
///   `finalizer_last_conversion_by_key` column family. No compatibility code: a 37.x database is
///   not opened or converted, and the node starts a new one under `v38`, so it resyncs.
/// - 37.2.0: A `block_header_by_height` row can hold a block's fat pointer without its signatures,
///   the 92 bytes with a digest in their place, for a block this node took on a proof. The length
///   tells the two apart. No migration. An older version reads such a block as corrupt.
/// - 37.1.0: Adds the `bft_block_without_signatures_by_height` and
///   `bft_fat_pointer_without_signatures_by_height` column families: the decided TFCs and
///   certificates this node took on proofs, holding a digest where the signatures were. Created
///   empty when the database is opened; no migration. An older version reads a height held there as
///   not stored.
/// - 37.0.0: every network upgrade through NU8, and staking actions carried as ZIP 248 bundles in
///   version 7 transactions. `ValueBalance` records are 88 bytes and `BlockInfo` records 92: they
///   gain the Network Sustainability Mechanism balance and the Future Dev and Legal Defense Fund
///   Lockbox. A post-quantum coin's `utxo_by_out_loc` row is its value with the top bit set, then
///   its format, scheme and commitment. Adds the `balance_by_pq_key` column family. No
///   compatibility code: a 36.x database is not opened or converted, and the node starts a new
///   one under `v37`, so it resyncs.
/// - 36.0.0: the column family of bonds is named `bond_by_key`. No compatibility code: a 35.x
///   database is not opened or converted, and the node starts a new one under `v36`, so it
///   resyncs.
/// - 35.1.0: Adds the `pow_certificate_history` column family: PoW certificate roots by height
///   and the current frontier. The upgrade starts with an empty history, so older blocks need no
///   backfill. Created empty when the database is opened.
/// - 35.0.0: an `aggregated_stakes_by_hash` row keeps the key of the first
///   `2 * active_roster_max_n` finalizers with a usable key in roster order, whatever slash forks
///   the node is configured with, and only the version of every other one with a key. The bytes
///   are laid out as in 34.0.0, but a 34.x row may hold different keys for the same block. No
///   compatibility code: a 34.x database is not opened or converted, and the node starts a new one
///   under `v35`, so it resyncs.
/// - 34.0.0: an `aggregated_stakes_by_hash` row's hot-key section holds the key of each finalizer
///   its snapshot seats and only the version of every other one with a key (an 8-byte entry). No
///   compatibility code: a 33.x database is not opened or converted, and the node starts a new one
///   under `v34`, so it resyncs.
/// - 33.0.0: post-quantum finalizer keys. Finalizer addresses are 48-byte zfinv2 addresses, in
///   stored staking actions and in the `finalizer_address_by_key` rows; a stored block's
///   certificate is a signer bitmap and tagged signatures. No compatibility code: a 32.x database
///   is not opened or converted, and the node starts a new one under `v33`, so it resyncs.
/// - 32.3.0: Adds the `finalizer_hot_key_certificate_by_id_version` column family: every hot-key
///   certificate a finalized block carried that came into force, by identity and version, so an
///   exported equivocation bundle can carry the certificates of the keys that signed it. Created
///   empty when the database is opened; no migration, since no earlier chain carries one.
/// - 32.2.0: Adds the `finalizer_hot_key_by_id` column family: each identity's published hot key
///   and its version. An `aggregated_stakes_by_hash` row may end with a section naming the hot
///   key of each staked identity that has one; a row without it reads as before. Created empty
///   when the database is opened; no migration, since no earlier chain carries a certificate.
/// - 32.1.0: Adds the `flyclient_node_by_end_height` column family: every perfect subtree of the
///   ZIP 221 history trees, which FlyClient proofs of the chain's work are cut from. Databases
///   from 32.0.0 and earlier are backfilled from the finalized blocks (`AddFlyclientNodes`
///   format upgrade); the node offers no proof until that finishes.
/// - 31.6.0: Adds the `bft_conflicting_certificates` column family: the certificate of each
///   conflicting BFT quorum this node has seen (a block other than the one it decided at that
///   height, with a valid certificate), by height and block, kept as evidence. Created empty when
///   the database is opened; no migration.
/// - 31.5.0: Adds the `tenderlink_wal_by_height` column family: this node's tenderlink WAL record
///   for each recent BFT height, holding what it signed there and what it is locked on, so a
///   restarted finalizer neither signs a second vote in a step nor votes against its lock.
///   Created empty when the database is opened; no migration.
/// - 31.4.0: Adds the `crosslink_bft_dropped` column family: one row, written when this node
///   drops BFT because following Π_bft's decision needs a reorganization below its committed
///   tip, so a restart can tell that state from a decided snapshot that was only lost with the
///   non-finalized state. Created empty when the database is opened; no migration.
/// - 31.3.0: Adds the `finalizer_address_by_key` column family: identity -> the first
///   `FinalizerAddress` whose stamp passes carried by a finalized Create target or Redelegate
///   from/to address. Databases from 31.2.0 and earlier are backfilled by scanning the finalized blocks'
///   staking actions (`AddFinalizerAddresses` format upgrade).
/// - 31.0.0: Crosslink staking action signatures. The txid digest now zeroes a staking
///   action's signature fields, so every stored transaction carrying a staking action gets a
///   new txid and block hashes containing one change with it. Requires a resync.
/// - 30.0.0: Crosslink staking actions drop their `challenge` fields: the create action's
///   `bond_salt` takes the freed slot and the finalizer kinds lose their second challenge, so
///   every staking action's wire layout and txid change. Requires a resync.
/// - 29.0.0: Crosslink bond keys. `Create` staking actions gain a
///   32-byte `bond_salt`, in both their wire encoding and their txid digest, so a stored block
///   holding a create-bond transaction written by an earlier format neither deserializes nor
///   hashes to its recorded txid. No compatibility code: requires a resync.
/// - 28.0.0: the NU6.3 Ironwood shielded pool. Adds the `ironwood_*` column families (initially
///   empty) and widens the chain value pool `ValueBalance` serialization from 40 to 48 bytes for
///   the `ironwood` pool (read code accepts 32/40/48-byte records). Also widens the history-tree
///   `zcash_history::Entry` records from 253 to 326 bytes, because NU6.3 adds Ironwood fields to
///   `zcash_history::NodeData` (read code accepts the legacy 253-byte width and zero-pads it up to
///   the current width). New CFs are created and the wider records are read in place when the
///   database is opened, so this is a major bump that is restorable from the previous major
///   database format version (no resync, no data migration).
const DATABASE_FORMAT_MINOR_VERSION: u64 = 0;

/// The database format patch version, incremented each time the on-disk database format has a
/// significant format compatibility fix.
const DATABASE_FORMAT_PATCH_VERSION: u64 = 0;

/// Returns the full semantic version of the currently running state database format code.
///
/// This is the version implemented by the Zebra code that's currently running,
/// the version on disk can be different.
pub fn state_database_format_version_in_code() -> Version {
    Version {
        major: DATABASE_FORMAT_VERSION,
        minor: DATABASE_FORMAT_MINOR_VERSION,
        patch: DATABASE_FORMAT_PATCH_VERSION,
        pre: semver::Prerelease::EMPTY,
        #[cfg(feature = "indexer")]
        build: semver::BuildMetadata::new("indexer").expect("hard-coded value should be valid"),
        #[cfg(not(feature = "indexer"))]
        build: semver::BuildMetadata::EMPTY,
    }
}

/// The name of the file containing the database version.
///
/// Note: This file has historically omitted the major database version.
///
/// Use [`Config::version_file_path()`] to get the path to this file.
pub(crate) const DATABASE_FORMAT_VERSION_FILE_NAME: &str = "version";

/// The maximum number of blocks to check for NU5 transactions,
/// before we assume we are on a pre-NU5 legacy chain.
///
/// Zebra usually only has to check back a few blocks on mainnet, but on testnet it can be a long
/// time between v5 transactions.
pub const MAX_LEGACY_CHAIN_BLOCKS: usize = 100_000;

/// The maximum number of non-finalized chain forks Zebra will track.
/// When this limit is reached, we drop the chain with the lowest work.
///
/// When the network is under heavy transaction load, there are around 5 active forks in the last
/// 100 blocks. (1 fork per 20 blocks.) When block propagation is efficient, there is around
/// 1 fork per 300 blocks.
///
/// This limits non-finalized chain memory, in the worst case, to around:
/// `10 forks * 1000 blocks * 2 MB per block = 20 GB`
pub const MAX_NON_FINALIZED_CHAIN_FORKS: usize = 10;

/// The maximum number of non-finalized chain forks Zebra will track on test networks.
///
/// Minimum-difficulty blocks can create many equal-work sibling forks at once (#11133). A fork of
/// coinbase-only blocks copies about 2.7 MB of indexes, so 100 of them use about 270 MB. Forks
/// over busy blocks are much larger, so Zebra also limits the index entries of all chains, to
/// [`MAX_NON_FINALIZED_INDEX_ENTRIES_TEST_NETWORKS`] on test networks.
pub const MAX_NON_FINALIZED_CHAIN_FORKS_TEST_NETWORKS: usize = 100;

/// The minimum number of blocks Zebra keeps in the best non-finalized chain when the index entry
/// limit makes it finalize blocks before the chain reaches [`MAX_BLOCK_REORG_HEIGHT`].
///
/// zcashd does not reorganize more than 99 blocks.
pub(crate) const MIN_NON_FINALIZED_BLOCKS_OVER_INDEX_LIMIT: u32 = 100;

/// The maximum total number of index entries in all non-finalized chains on test networks.
///
/// Test networks have a lower limit than Mainnet, because they keep ten times as many forks.
///
/// Chains index their blocks, transactions, transparent outputs and spends, and nullifiers, at
/// about 1 KB per entry, and count the blocks they share with other chains once. When the total
/// passes this limit, Zebra drops the chain with the lowest work, but keeps the best chain and the
/// most recently inserted chain.
///
/// If the best and newest chains alone pass the limit, Zebra also finalizes blocks early, but keeps
/// at least 100 blocks.
pub const MAX_NON_FINALIZED_INDEX_ENTRIES_TEST_NETWORKS: usize = 2_000_000;

/// The maximum total number of index entries in all non-finalized chains on Mainnet.
///
/// Zebra counts entries, drops chains, and finalizes blocks early as it does for
/// [`MAX_NON_FINALIZED_INDEX_ENTRIES_TEST_NETWORKS`].
///
/// A block filled with the smallest transparent outputs has about 62,000 entries, so this is
/// the size of [`MIN_NON_FINALIZED_BLOCKS_OVER_INDEX_LIMIT`] of the densest blocks, which use about
/// 5 GB. A lower limit would not save memory, because Zebra keeps that many blocks anyway.
pub const MAX_NON_FINALIZED_INDEX_ENTRIES: usize = 6_200_000;

/// The maximum number of block hashes allowed in `getblocks` responses in the Zcash network protocol.
pub const MAX_FIND_BLOCK_HASHES_RESULTS: u32 = 500;

/// The maximum number of block headers allowed in `getheaders` responses in the Zcash network protocol.
pub const MAX_FIND_BLOCK_HEADERS_RESULTS: u32 = 160;

/// The maximum number of invalidated block records.
///
/// Each record can hold a chain of invalidated descendants up to the rollback
/// window ([`MAX_BLOCK_REORG_HEIGHT`]) deep, so this limits the memory use, in
/// the worst case, to around:
/// `100 entries * up to 1000 blocks * 2 MB per block = 200 GB`
pub const MAX_INVALIDATED_BLOCKS: usize = 100;

lazy_static! {
    /// Regex that matches the panic when another process holds the state database lock.
    pub static ref LOCK_FILE_ERROR: Regex = Regex::new("is locked by another process").expect("regex is valid");
}
