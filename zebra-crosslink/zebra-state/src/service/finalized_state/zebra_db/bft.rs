//! Decided BFT chain database access and write methods.

use zcash_primitives::bft::{TFC, BftHeight64, TFCHash, FatPointerToTFC};

use zebra_chain::block::{self, Height};

use crate::service::finalized_state::{
    disk_db::DiskWriteBatch,
    disk_format::bft::{BftConflictKey, BftHeight, StoredTFC, StoredFatPointer},
    disk_format::fin::{FinKey, FinMarker},
    zebra_db::ZebraDb,
    TypedColumnFamily,
};

/// The name of the decided TFC by BFT height column family.
pub const BFT_BLOCK_BY_HEIGHT: &str = "bft_block_by_height";

/// The name of the BFT fat pointer by BFT height column family.
pub const BFT_FAT_POINTER_BY_HEIGHT: &str = "bft_fat_pointer_by_height";

/// The name of the column family recording that this database dropped BFT.
pub const CROSSLINK_BFT_DROPPED: &str = "crosslink_bft_dropped";

/// The certificate of each conflicting quorum this node has seen: one for a block other than the
/// one it decided at that height. Kept as evidence of who signed both.
pub const BFT_CONFLICTING_CERTIFICATES: &str = "bft_conflicting_certificates";

pub type BftConflictingCertificatesCf<'cf> = TypedColumnFamily<'cf, BftConflictKey, StoredFatPointer>;

/// The type for reading decided TFCs from the database.
pub type TFCByHeightCf<'cf> = TypedColumnFamily<'cf, BftHeight, StoredTFC>;

/// The type for reading BFT fat pointers from the database.
pub type BftFatPointerByHeightCf<'cf> = TypedColumnFamily<'cf, BftHeight, StoredFatPointer>;

/// The type for reading the dropped-BFT record. It is one block, as for `fin`, so it reuses that
/// row's key and value types.
pub type CrosslinkBftDroppedCf<'cf> = TypedColumnFamily<'cf, FinKey, FinMarker>;

/// One decided BFT height as the database holds it: its block and its certificate.
pub struct StoredDecision {
    pub block: TFC,
    pub fat_pointer: FatPointerToTFC,
}

impl ZebraDb {
    fn tfc_by_height_cf(&self) -> TFCByHeightCf<'_> {
        TFCByHeightCf::new(&self.db, BFT_BLOCK_BY_HEIGHT)
            .expect("column family was created when database was created")
    }

    fn bft_fat_pointer_by_height_cf(&self) -> BftFatPointerByHeightCf<'_> {
        BftFatPointerByHeightCf::new(&self.db, BFT_FAT_POINTER_BY_HEIGHT)
            .expect("column family was created when database was created")
    }

    fn crosslink_bft_dropped_cf(&self) -> CrosslinkBftDroppedCf<'_> {
        CrosslinkBftDroppedCf::new(&self.db, CROSSLINK_BFT_DROPPED)
            .expect("column family was created when database was created")
    }

    fn bft_conflicting_certificates_cf(&self) -> BftConflictingCertificatesCf<'_> {
        BftConflictingCertificatesCf::new(&self.db, BFT_CONFLICTING_CERTIFICATES)
            .expect("column family was created when database was created")
    }

    /// Keeps the certificate of a conflicting quorum at `height` for block `other`.
    pub fn write_bft_conflicting_certificate(&self, height: BftHeight, other: TFCHash, fat_pointer: &FatPointerToTFC) -> Result<(), rocksdb::Error> {
        let mut batch = DiskWriteBatch::new();
        // zs_insert writes into the batch and returns it; the batch is committed below.
        let _ = self
            .bft_conflicting_certificates_cf()
            .with_batch_for_writing(&mut batch)
            .zs_insert(&BftConflictKey { height: height.0, other: other.0 }, &StoredFatPointer(fat_pointer.clone()));
        // The competing certificate may never be seen again after a crash.
        self.db.write_synced(batch)
    }

    /// Every conflicting certificate this node keeps, by height then block.
    pub fn bft_conflicting_certificates(&self) -> Vec<(BftHeight, TFCHash, FatPointerToTFC)> {
        self.bft_conflicting_certificates_cf()
            .zs_items_in_range_ordered(..)
            .into_iter()
            .map(|(key, fat_pointer)| (BftHeight(key.height), TFCHash(key.other), fat_pointer.0))
            .collect()
    }

    /// The decided BFT chain, ascending from height 0. Stops at the first gap: a crash before
    /// a row lands leaves a short chain, which resumes by re-deciding that height rather than by
    /// loading past the hole. A row is written before its snapshot is durable (the snapshot can
    /// still be only in the non-finalized state), so a loaded row may name a snapshot this state
    /// does not hold; `restore` resumes BFT below the first such row.
    pub fn bft_chain(&self) -> Vec<StoredDecision> {
        let blocks = self.tfc_by_height_cf().zs_items_in_range_ordered(..);
        let fat_pointers = self.bft_fat_pointer_by_height_cf().zs_items_in_range_ordered(..);

        let mut chain = Vec::with_capacity(blocks.len());
        for (i, (height, block)) in blocks.into_iter().enumerate() {
            if BftHeight64::from(height) != BftHeight64::from_index(i) {
                break;
            }
            let Some(fat_pointer) = fat_pointers.get(&height) else { break; };
            chain.push(StoredDecision { block: block.0, fat_pointer: fat_pointer.0.clone() });
        }
        chain
    }

    /// The decided height `height`, or `None` if its block or fat pointer is missing. Read alone,
    /// so a caller walking the chain holds one decision at a time rather than all of them (see
    /// [`Self::bft_chain`], which reads every row at once).
    pub fn bft_decision(&self, height: BftHeight) -> Option<StoredDecision> {
        let block = self.tfc_by_height_cf().zs_get(&height)?;
        let fat_pointer = self.bft_fat_pointer_by_height_cf().zs_get(&height)?;
        Some(StoredDecision { block: block.0, fat_pointer: fat_pointer.0 })
    }

    /// Up to `count` decided heights from `from` on, ascending, stopping at the first gap like
    /// [`Self::bft_chain`]: what a peer catching up asks for. Read one height at a time, and no
    /// further once the decisions read reach `byte_budget` (the last one may cross it), so a
    /// request costs what its answer can carry, not `count` reads.
    pub fn bft_decisions(&self, from: BftHeight, count: u32, byte_budget: usize) -> Vec<StoredDecision> {
        /// Counts the bytes a serializer writes, without keeping them.
        struct ByteCount(usize);
        impl std::io::Write for ByteCount {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0 += buf.len();
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let (blocks, fat_pointers) = (self.tfc_by_height_cf(), self.bft_fat_pointer_by_height_cf());
        let mut decisions = Vec::new();
        let mut bytes = 0usize;
        for height in (from.0..from.0.saturating_add(count)).map(BftHeight) {
            if bytes >= byte_budget {
                break;
            }
            let (Some(block), Some(fat_pointer)) = (blocks.zs_get(&height), fat_pointers.zs_get(&height)) else { break };
            let mut size = ByteCount(0);
            block.0.zcash_serialize(&mut size).expect("counting bytes cannot fail");
            fat_pointer.0.zcash_serialize(&mut size).expect("counting bytes cannot fail");
            bytes += size.0;
            decisions.push(StoredDecision { block: block.0, fat_pointer: fat_pointer.0 });
        }
        decisions
    }

    /// Write one decided BFT height. The roster is not stored: it is recomputed from the bonds
    /// at the block's snapshot on every load.
    pub fn write_bft_decision(&self, height: BftHeight, block: &TFC, fat_pointer: &FatPointerToTFC) -> Result<(), rocksdb::Error> {
        let mut batch = DiskWriteBatch::new();
        // zs_insert writes into the batch and returns it; the batch is committed below.
        let _ = self.tfc_by_height_cf()
            .with_batch_for_writing(&mut batch)
            .zs_insert(&height, &StoredTFC(block.clone()));
        let _ = self.bft_fat_pointer_by_height_cf()
            .with_batch_for_writing(&mut batch)
            .zs_insert(&height, &StoredFatPointer(fat_pointer.clone()));
        // Persist the decision and certificate together before publishing the decided tip.
        self.db.write_synced(batch)
    }

    /// The decided-chain block this node could not follow when it dropped BFT, or `None` on a
    /// database that never dropped it. Once written it is never cleared: only a resync rejoins
    /// BFT (Rule B4 of the Trailing Finality ZIP).
    pub fn crosslink_bft_dropped(&self) -> Option<(Height, block::Hash)> {
        self.crosslink_bft_dropped_cf().zs_get(&FinKey).map(|m| (m.height, m.hash))
    }

    /// Record that BFT was dropped because following Π_bft needs `hash` at `height`, a block
    /// this node can no longer hold.
    pub fn write_crosslink_bft_dropped(
        &self,
        height: Height,
        hash: block::Hash,
    ) -> Result<(), rocksdb::Error> {
        let mut batch = DiskWriteBatch::new();
        // zs_insert writes into the batch and returns it; the batch is committed below.
        let _ = self.crosslink_bft_dropped_cf()
            .with_batch_for_writing(&mut batch)
            .zs_insert(&FinKey, &FinMarker { height, hash });
        // A restart must preserve the drop even if no later block write reaches disk.
        self.db.write_synced(batch)
    }

    /// Counts row operations, not disk bytes, for tests with a single writer.
    #[cfg(test)]
    pub(crate) fn test_sequence_number(&self) -> u64 {
        self.db.test_sequence_number()
    }
}
