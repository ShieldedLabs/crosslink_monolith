use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::DirEntry,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use hex::ToHex;
use zebra_chain::{
    amount::Amount,
    block::{self, fat_pointer_history::Leaf, Block, Height},
    parameters::ShieldedPoolFreezes,
    serialization::{ZcashDeserializeInto, ZcashSerialize},
};

use crate::{
    ContextuallyVerifiedBlock, IntoDisk, NonFinalizedState, SemanticallyVerifiedBlock,
    WatchReceiver, ZebraDb,
};

#[cfg(not(test))]
use crate::service::write::validate_and_commit_with_leaf;

/// The minimum duration that Zebra will wait between updates to the non-finalized state backup cache.
pub(crate) const MIN_DURATION_BETWEEN_BACKUP_UPDATES: Duration = Duration::from_secs(5);

// Directory enumeration loses admission order. Save the incumbent only when
// work alone cannot identify it. Older backups simply use replay order.
const TIED_TIP: &str = "tied-tip";

/// Accepts an optional path to the non-finalized state backup directory and a handle to the database.
///
/// Looks for blocks above the finalized tip height in the backup directory (if a path was provided) and
/// attempts to commit them to the non-finalized state.
///
/// Doesn't restore a block with a component in a pool that `shielded_pool_freezes` freezes at its
/// height, or the blocks after it in its chain. Restoring doesn't verify transactions, and the
/// block write task can finalize the restored blocks before Zebra checks its stored chain.
///
/// Returns the resulting non-finalized state.
pub(super) fn restore_backup(
    mut non_finalized_state: NonFinalizedState,
    backup_dir_path: &Path,
    finalized_state: &ZebraDb,
    shielded_pool_freezes: &ShieldedPoolFreezes,
) -> NonFinalizedState {
    let started = Instant::now();
    let mut restored_blocks: usize = 0;
    let mut store = BTreeMap::<Height, Vec<_>>::new();
    // The blocks with a component in a frozen pool, and the blocks after them in their chains.
    let mut frozen_chain_blocks: HashSet<block::Hash> = HashSet::new();
    let mut blocks_after_frozen_blocks: usize = 0;

    for (block, leaf) in read_non_finalized_blocks_from_backup(backup_dir_path, finalized_state) {
        store.entry(block.height).or_default().push((block, leaf));
    }

    'restore: for (height, blocks) in store {
        for (block, leaf) in blocks {
            // Restoring can't finalize blocks, so a backup that is over the limits, such as one
            // written before the index entry limit, would be rebuilt in memory whole. The block
            // write task finalizes the restored blocks, and the rest are downloaded again.
            if non_finalized_state.should_finalize_root() {
                tracing::warn!(
                    ?height,
                    "the non-finalized backup is over the non-finalized state limits: \
                     not restoring its remaining blocks"
                );
                break 'restore;
            }

            // A block can't be committed without its parent, and a failed commit logs the whole
            // block, so skip the blocks after a block in a frozen pool here. Blocks are restored
            // in height order, so a parent is always checked before its children.
            if frozen_chain_blocks.contains(&block.block.header.previous_block_hash) {
                frozen_chain_blocks.insert(block.hash);
                blocks_after_frozen_blocks += 1;
                continue;
            }

            if let Some((pool, freeze)) = block.block.transactions.iter().find_map(|transaction| {
                shielded_pool_freezes.frozen_pool_used_by(transaction, height)
            }) {
                tracing::warn!(
                    ?height,
                    hash = ?block.hash,
                    %pool,
                    freeze_height = ?freeze.height,
                    "not restoring a non-finalized block from the backup directory: it has a \
                     component in a frozen shielded pool"
                );
                frozen_chain_blocks.insert(block.hash);
                continue;
            }
            #[cfg(test)]
            let commit_result = if non_finalized_state
                .any_chain_contains(&block.block.header.previous_block_hash)
            {
                non_finalized_state.commit_block_with_leaf(block, finalized_state, leaf)
            } else {
                non_finalized_state.commit_new_chain_with_leaf(block, finalized_state, leaf)
            };

            #[cfg(not(test))]
            let commit_result =
                validate_and_commit_with_leaf(finalized_state, &mut non_finalized_state, block, leaf);

            // Re-computes the block hash in case the hash from the filename is wrong.
            if let Err(commit_error) = commit_result {
                tracing::warn!(
                    ?commit_error,
                    ?height,
                    "failed to commit non-finalized block from backup directory"
                );
            } else {
                restored_blocks += 1;
            }
        }
    }

    // An incomplete or stale backup can never promote a lower-work branch.
    if let Ok(bytes) = std::fs::read(backup_dir_path.join(TIED_TIP)) {
        let chains = &mut non_finalized_state.chain_set;
        if let Some(best) = chains.last() {
            if let Some(index) = chains.iter().position(|chain| {
                chain.partial_cumulative_work == best.partial_cumulative_work
                    && chain.non_finalized_tip_hash().0 == bytes.as_slice()
            }) {
                chains[index..].rotate_left(1);
            }
        }
    }
    if blocks_after_frozen_blocks > 0 {
        tracing::warn!(
            blocks_after_frozen_blocks,
            "not restoring the non-finalized blocks in the backup directory that come after a \
             block with a component in a frozen shielded pool"
        );
    }

    // A restore holds far fewer blocks than f64 represents exactly.
    metrics::gauge!("state.memory.backup.restored.block.count").set(restored_blocks as f64);
    metrics::gauge!("state.memory.backup.restore.duration_seconds")
        .set(started.elapsed().as_secs_f64());

    non_finalized_state
}

/// Updates the non-finalized state backup cache by writing any blocks that are in the
/// non-finalized state but missing in the backup cache, and deleting any backup files
/// that are no longer present in the non-finalized state.
///
/// `backup_blocks` should be the current contents of the backup directory, obtained by
/// calling [`list_backup_dir_entries`] before the non-finalized state was updated.
///
/// Returns whether all file operations succeeded. This function performs blocking I/O
/// and must run in a blocking context or in [`tokio::task::spawn_blocking`].
pub(super) fn update_non_finalized_state_backup(
    backup_dir_path: &Path,
    non_finalized_state: &NonFinalizedState,
    mut backup_blocks: HashMap<block::Hash, PathBuf>,
) -> bool {
    let mut saved = true;
    let mut seen = HashSet::new();
    for block in non_finalized_state
        .chain_iter()
        .flat_map(|chain| chain.blocks.values())
        // Chains share the blocks below their fork point, so only check each block once.
        .filter(|block| seen.insert(block.hash))
        // Remove blocks from `backup_blocks` that are present in the non-finalized state
        .filter(|block| backup_blocks.remove(&block.hash).is_none())
    {
        // This loop will typically iterate only once, but may write multiple blocks if it misses
        // some non-finalized state changes while waiting for I/O ops.
        if let Err(err) = write_backup_block(backup_dir_path, block) {
            saved = false;
            tracing::warn!(?err, "failed to write non-finalized state backup block");
        }
    }

    // Remove any backup blocks that are not present in the non-finalized state.
    for (_, outdated_backup_block_path) in backup_blocks {
        if let Err(delete_error) = std::fs::remove_file(outdated_backup_block_path) {
            saved = false;
            tracing::warn!(?delete_error, "failed to delete backup block file");
        }
    }
    let mut chains = non_finalized_state.chain_iter();
    let tied_tip = match (chains.next(), chains.next()) {
        (Some(best), Some(next)) if best.partial_cumulative_work == next.partial_cumulative_work => {
            Some(best.non_finalized_tip_hash())
        }
        _ => None,
    };
    let path = backup_dir_path.join(TIED_TIP);
    let result = match tied_tip {
        Some(hash) if std::fs::read(&path).ok().as_deref() != Some(&hash.0) => {
            write_backup_bytes(backup_dir_path, TIED_TIP, &hash.0)
        }
        None if path.exists() => std::fs::remove_file(path),
        _ => Ok(()),
    };
    if let Err(err) = result {
        tracing::warn!(?err, "failed to save equal-work tip preference");
        saved = false;
    }
    saved
}

/// Updates the non-finalized state backup cache whenever the non-finalized state changes,
/// deleting any outdated backup files and writing any blocks that are in the non-finalized
/// state but missing in the backup cache.
/// An owned backup worker. Finish after the block writer stops, before dropping Tokio.
#[derive(Debug)]
pub struct BackupTask {
    shutdown: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}

impl BackupTask {
    pub(super) fn spawn(receiver: WatchReceiver<NonFinalizedState>, path: PathBuf) -> Self {
        let (shutdown, stop) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(run_backup_task(receiver, path, stop));
        Self { shutdown, task }
    }

    /// Write the latest snapshot, without waiting for the normal rate limit.
    pub(crate) async fn finish(self) {
        let _ = self.shutdown.send(());
        self.task.await.expect("non-finalized backup worker panicked during shutdown");
    }
}

async fn run_backup_task(
    mut non_finalized_state_receiver: WatchReceiver<NonFinalizedState>,
    backup_dir_path: PathBuf,
    mut shutdown: tokio::sync::oneshot::Receiver<()>,
) {
    loop {
        let rate_limit = tokio::time::sleep(MIN_DURATION_BETWEEN_BACKUP_UPDATES);
        let backup_blocks: HashMap<block::Hash, PathBuf> = {
            let backup_dir_path = backup_dir_path.clone();
            tokio::task::spawn_blocking(move || list_backup_dir_entries(&backup_dir_path))
                .await
                .expect("failed to join blocking task when reading in backup task")
                .collect()
        };

        let final_snapshot = tokio::select! {
            biased;
            _ = &mut shutdown => true,
            changed = async {
                let result = non_finalized_state_receiver.changed().await;
                rate_limit.await;
                result
            } => changed.is_err(),
        };

        let latest_non_finalized_state = non_finalized_state_receiver.cloned_watch_data();

        let backup_dir_path = backup_dir_path.clone();
        let saved = tokio::task::spawn_blocking(move || {
            update_non_finalized_state_backup(
                &backup_dir_path,
                &latest_non_finalized_state,
                backup_blocks,
            )
        })
        .await
        .expect("failed to join blocking task when writing in backup task");
        if final_snapshot {
            if saved {
                tracing::info!("non-finalized backup saved latest committed state for shutdown");
            } else {
                tracing::error!("non-finalized backup could not save latest committed state for shutdown");
            }
            break;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct NonFinalizedBlockBackup {
    block: Arc<Block>,
    deferred_pool_balance_change: Amount,
    /// Whether this block paid PoS issuance; see [`SemanticallyVerifiedBlock::pos_payout`].
    ///
    /// Backed up for the same reason as the deferred pool change: it is not recoverable from the
    /// block bytes. It is decided by the crosslink fat-pointer gate, which does not run on
    /// restore, so a restored block rebuilt from its bytes alone would re-enter the chain minting
    /// nothing while every other node had already paid it -- a stake divergence between nodes
    /// that were agreeing a moment earlier, and, through the roster, a BFT liveness failure.
    pos_payout: bool,
    /// Non-null active citation, checked before this block entered the cache.
    /// The roster index is reconstructed from these PoW snapshots at startup.
    leaf: Option<Leaf>,
}

impl From<&ContextuallyVerifiedBlock> for NonFinalizedBlockBackup {
    fn from(cv_block: &ContextuallyVerifiedBlock) -> Self {
        Self {
            block: cv_block.block.clone(),
            deferred_pool_balance_change: cv_block.chain_value_pool_change.deferred_amount(),
            pos_payout: cv_block.pos_payout,
            leaf: cv_block.pointer_history.as_ref().and_then(|tree| tree.last().cloned()),
        }
    }
}

impl NonFinalizedBlockBackup {
    /// Encodes a [`NonFinalizedBlockBackup`] as a vector of bytes.
    fn as_bytes(&self) -> Vec<u8> {
        let holds_signatures = self.block.holds_signatures();
        let block_bytes = if holds_signatures {
            self.block.zcash_serialize_to_vec()
        } else {
            self.block.zcash_serialize_without_signatures()
        }
        .expect("verified block header version should be valid");

        let deferred_pool_balance_change_bytes =
            self.deferred_pool_balance_change.as_bytes().to_vec();

        // Bit 1, set for a block with a citation, adds a bitmap plus the digest of the exact pointer including signer keys.
        // Bit 2 is set for a block held, and so written, without its citation's signatures.
        let mut bytes = deferred_pool_balance_change_bytes;
        bytes.push(u8::from(self.pos_payout) | (u8::from(self.leaf.is_some()) << 1) | (u8::from(!holds_signatures) << 2));
        if let Some(leaf) = &self.leaf {
            bytes.extend_from_slice(&leaf.bitmap());
            bytes.extend_from_slice(&block::fat_pointer_digest(&self.block.fat_pointer_to_tfc));
        }
        bytes.extend_from_slice(&block_bytes);
        bytes
    }

    /// Constructs a new [`NonFinalizedBlockBackup`] from a vector of bytes.
    #[allow(clippy::unwrap_in_result)]
    fn from_bytes(bytes: Vec<u8>) -> Result<Self, io::Error> {
        let (deferred_pool_balance_change_bytes, rest) = bytes
            .split_at_checked(size_of::<Amount>())
            .ok_or(io::Error::new(
                ErrorKind::InvalidInput,
                "input is too short",
            ))?;

        // A file written before `pos_payout` was added has block bytes where this byte is, so it
        // fails to deserialize below and the block is simply re-downloaded.
        let invalid = || io::Error::new(ErrorKind::InvalidData, "invalid cached block or citation");
        let (&flags, rest) = rest.split_first().ok_or_else(invalid)?;
        if flags & !7 != 0 {
            return Err(invalid());
        }
        let (witness, mut block_bytes) = rest
            .split_at_checked(if flags & 2 == 0 { 0 } else { 64 })
            .ok_or_else(invalid)?;
        let block: Block = if flags & 4 == 0 {
            let block = (&mut block_bytes)
                .zcash_deserialize_into()
                .map_err(|err| io::Error::new(ErrorKind::InvalidData, err))?;
            if !block_bytes.is_empty() {
                return Err(invalid());
            }
            block
        } else {
            Block::zcash_deserialize_without_signatures(block_bytes)
                .map_err(|err| io::Error::new(ErrorKind::InvalidData, err))?
        };
        let leaf = if witness.is_empty() {
            None
        } else {
            let pointer = &block.fat_pointer_to_tfc;
            if witness[32..] != block::fat_pointer_digest(pointer) {
                return Err(invalid());
            }
            let bitmap = witness[..32].try_into().map_err(|_| invalid())?;
            Some(Leaf::from_cached_bitmap(pointer, bitmap).ok_or_else(invalid)?)
        };

        Ok(Self {
            block: Arc::new(block),
            leaf,
            deferred_pool_balance_change: Amount::from_bytes(
                deferred_pool_balance_change_bytes
                    .try_into()
                    .expect("slice from `split_at_checked()` should fit in [u8; 8]"),
            )
            .map_err(|err| io::Error::new(ErrorKind::InvalidData, err))?,
            pos_payout: flags & 1 != 0,
        })
    }
}

/// Writes a block to a file in the provided non-finalized state backup cache directory path.
fn write_backup_block(backup_dir_path: &Path, block: &ContextuallyVerifiedBlock) -> io::Result<()> {
    let name: String = block.hash.encode_hex();
    let backup: NonFinalizedBlockBackup = block.into();
    write_backup_bytes(backup_dir_path, &name, &backup.as_bytes())
}

fn write_backup_bytes(backup_dir_path: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;

    let path = backup_dir_path.join(name);
    let temporary = backup_dir_path.join(format!(".{name}.tmp"));
    let result = (|| {
        // Publish only a complete, flushed block. A failed write must not leave
        // a hash-named partial file that future snapshots mistake for a backup.
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}

/// Reads blocks from the provided non-finalized state backup directory path.
///
/// Returns any blocks that are valid and not present in the finalized state.
fn read_non_finalized_blocks_from_backup<'a>(
    backup_dir_path: &Path,
    finalized_state: &'a ZebraDb,
) -> impl Iterator<Item = (SemanticallyVerifiedBlock, Option<Leaf>)> + 'a {
    list_backup_dir_entries(backup_dir_path)
        // It's okay to leave the file here, the backup task will delete it as long as
        // the block is not added to the non-finalized state.
        .filter(|&(block_hash, _)| !finalized_state.contains_hash(block_hash))
        .filter_map(|(block_hash, file_path)| match std::fs::read(file_path) {
            Ok(block_bytes) => Some((block_hash, block_bytes)),
            Err(err) => {
                tracing::warn!(?err, "failed to open non-finalized state backup block file");
                None
            }
        })
        .filter_map(|(expected_block_hash, backup_block_file_contents)| {
            match NonFinalizedBlockBackup::from_bytes(backup_block_file_contents) {
                Ok(NonFinalizedBlockBackup {
                    block,
                    deferred_pool_balance_change: _,
                    pos_payout,
                    leaf,
                }) if block.coinbase_height().is_some() => {
                    let mut block = SemanticallyVerifiedBlock::from(block);
                    // The gate does not run on restore, so the verdict comes from the backup.
                    block.pos_payout = pos_payout;
                    if block.hash != expected_block_hash {
                        tracing::warn!(
                            block_hash = ?block.hash,
                            ?expected_block_hash,
                            "wrong block hash in file name"
                        );
                    }
                    Some((block, leaf))
                }
                Ok(block) => {
                    tracing::warn!(
                        ?block,
                        "invalid non-finalized backup block, missing coinbase height"
                    );
                    None
                }
                Err(err) => {
                    tracing::warn!(
                        ?err,
                        "failed to deserialize non-finalized backup data into block"
                    );
                    None
                }
            }
        })
}

/// Accepts a backup directory path, opens the directory, converts its entries
/// filenames to block hashes, and deletes any entries with invalid file names.
///
/// # Panics
///
/// If the provided path cannot be opened as a directory.
/// See [`read_backup_dir`] for more details.
pub(super) fn list_backup_dir_entries(
    backup_dir_path: &Path,
) -> impl Iterator<Item = (block::Hash, PathBuf)> {
    read_backup_dir(backup_dir_path).filter_map(process_backup_dir_entry)
}

/// Accepts a backup directory path and opens the directory.
///
/// Returns an iterator over all [`DirEntry`]s in the directory that are successfully read.
///
/// # Panics
///
/// If the provided path cannot be opened as a directory.
fn read_backup_dir(backup_dir_path: &Path) -> impl Iterator<Item = DirEntry> {
    std::fs::read_dir(backup_dir_path)
        .expect("failed to read non-finalized state backup directory")
        .filter_map(|entry| match entry {
            Ok(entry) => Some(entry),
            Err(io_err) => {
                tracing::warn!(
                    ?io_err,
                    "failed to read DirEntry in non-finalized state backup dir"
                );

                None
            }
        })
}

/// Accepts a [`DirEntry`] from the non-finalized state backup directory and
/// parses the filename into a block hash.
///
/// Returns the block hash and the file path if successful, or
/// returns None and deletes the file at the entry path otherwise.
fn process_backup_dir_entry(entry: DirEntry) -> Option<(block::Hash, PathBuf)> {
    let delete_file = || {
        if let Err(delete_error) = std::fs::remove_file(entry.path()) {
            tracing::warn!(?delete_error, "failed to delete backup block file");
        }
    };

    let block_file_name = match entry.file_name().into_string() {
        Ok(block_hash) => block_hash,
        Err(err) => {
            tracing::warn!(
                ?err,
                "failed to convert OsString to String, attempting to delete file"
            );

            delete_file();
            return None;
        }
    };

    if block_file_name == TIED_TIP {
        return None;
    }

    let block_hash: block::Hash = match block_file_name.parse() {
        Ok(block_hash) => block_hash,
        Err(err) => {
            tracing::warn!(
                ?err,
                "failed to parse hex-encoded block hash from file name, attempting to delete file"
            );

            delete_file();
            return None;
        }
    };

    Some((block_hash, entry.path()))
}

#[cfg(test)]
mod atomic_backup_tests {
    use super::write_backup_bytes;
    use super::{Leaf, NonFinalizedBlockBackup};
    use std::sync::Arc;
    use zebra_chain::{
        amount::Amount,
        block::Block,
        serialization::ZcashDeserializeInto,
    };
    use zcash_primitives::bft::{scheme::TaggedSignature, BftHeight64, Certificate, FatPointerToTFC, TFCHash};

    #[test]
    fn backup_witness_binds_the_exact_pointer_and_rejects_corruption() {
        let mut block: Block = zebra_test::vectors::BLOCK_MAINNET_434873_BYTES
            .zcash_deserialize_into()
            .unwrap();
        block.header = Arc::new(zebra_chain::block::Header {
            version: 5,
            ..block.header.as_ref().clone()
        });
        let pointer = FatPointerToTFC::from_parts(
            TFCHash([7; 32]),
            BftHeight64(1),
            0,
            Certificate::from_signers([(0, TaggedSignature::ed25519([9; 64]))]).unwrap(),
        );
        block.fat_pointer_to_tfc = pointer.clone();
        let mut bitmap = [0; 32];
        bitmap[0] = 1;
        let leaf = Leaf::from_cached_bitmap(&pointer, bitmap).unwrap();
        let backup = NonFinalizedBlockBackup {
            block: Arc::new(block),
            deferred_pool_balance_change: Amount::zero(),
            pos_payout: true,
            leaf: Some(leaf.clone()),
        };
        let encoded = backup.as_bytes();
        assert_eq!(encoded[8], 3);
        assert_eq!(NonFinalizedBlockBackup::from_bytes(encoded.clone()).unwrap(), backup);
        for offset in [9, 41] {
            let mut damaged = encoded.clone();
            damaged[offset] ^= 1;
            assert!(NonFinalizedBlockBackup::from_bytes(damaged).is_err(), "offset {offset}");
        }
        let mut invalid_flags = encoded.clone();
        invalid_flags[8] |= 8;
        assert!(NonFinalizedBlockBackup::from_bytes(invalid_flags).is_err());
        assert!(NonFinalizedBlockBackup::from_bytes(encoded[..encoded.len() - 1].to_vec()).is_err());
        let mut trailing = encoded;
        trailing.push(0);
        assert!(NonFinalizedBlockBackup::from_bytes(trailing).is_err());

        let mut without = backup;
        let block = Arc::make_mut(&mut without.block);
        block.fat_pointer_to_tfc.certificate = block.fat_pointer_to_tfc.certificate.without_signatures();
        let encoded = without.as_bytes();
        assert_eq!(encoded[8], 7);
        assert_eq!(NonFinalizedBlockBackup::from_bytes(encoded).unwrap(), without);
    }

    #[test]
    fn backup_publishes_complete_bytes_and_removes_temporary_file() {
        let directory = tempfile::tempdir().unwrap();
        write_backup_bytes(directory.path(), "block", b"complete block").unwrap();
        assert_eq!(std::fs::read(directory.path().join("block")).unwrap(), b"complete block");
        assert!(!directory.path().join(".block.tmp").exists());
    }

    #[test]
    fn failed_publication_keeps_old_entry_and_removes_temporary_file() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("block");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("sentinel"), b"existing").unwrap();
        assert!(write_backup_bytes(directory.path(), "block", b"new block").is_err());
        assert_eq!(std::fs::read(target.join("sentinel")).unwrap(), b"existing");
        assert!(!directory.path().join(".block.tmp").exists());
    }
}
