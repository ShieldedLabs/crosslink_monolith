//! Decided BFT chain database access and write methods.

use zcash_primitives::bft::{TFC, BftHeight64, TFCHash, FatPointerToTFC, TMSig};

use zebra_chain::block::{self, Height};

use crate::service::finalized_state::{
    disk_db::DiskWriteBatch,
    disk_format::bft::{BftConflictKey, BftHeight, ProposalSignatures, StoredTFC, StoredFatPointer, TenderlinkWalRecord},
    disk_format::fin::{FinKey, FinMarker},
    zebra_db::ZebraDb,
    TypedColumnFamily,
};

/// The name of the decided TFC by BFT height column family.
pub const BFT_BLOCK_BY_HEIGHT: &str = "bft_block_by_height";

/// The name of the BFT fat pointer by BFT height column family.
pub const BFT_FAT_POINTER_BY_HEIGHT: &str = "bft_fat_pointer_by_height";

/// The name of the BFT proposal signatures by BFT height column family.
pub const BFT_PROPOSAL_SIGS_BY_HEIGHT: &str = "bft_proposal_sigs_by_height";

/// The name of the column family recording that this database dropped BFT.
pub const CROSSLINK_BFT_DROPPED: &str = "crosslink_bft_dropped";

/// The name of this node's tenderlink WAL column family, by BFT height.
pub const TENDERLINK_WAL_BY_HEIGHT: &str = "tenderlink_wal_by_height";

/// The certificate of each conflicting quorum this node has seen: one for a block other than the
/// one it decided at that height. Kept as evidence of who signed both.
pub const BFT_CONFLICTING_CERTIFICATES: &str = "bft_conflicting_certificates";

/// The type for reading this node's tenderlink WAL records.
pub type TenderlinkWalByHeightCf<'cf> = TypedColumnFamily<'cf, BftHeight, TenderlinkWalRecord>;

pub type BftConflictingCertificatesCf<'cf> = TypedColumnFamily<'cf, BftConflictKey, StoredFatPointer>;

/// The type for reading decided TFCs from the database.
pub type TFCByHeightCf<'cf> = TypedColumnFamily<'cf, BftHeight, StoredTFC>;

/// The type for reading BFT fat pointers from the database.
pub type BftFatPointerByHeightCf<'cf> = TypedColumnFamily<'cf, BftHeight, StoredFatPointer>;

/// The type for reading BFT proposal signatures from the database.
pub type BftProposalSigsByHeightCf<'cf> = TypedColumnFamily<'cf, BftHeight, ProposalSignatures>;

/// The type for reading the dropped-BFT record. It is one block, as for `fin`, so it reuses that
/// row's key and value types.
pub type CrosslinkBftDroppedCf<'cf> = TypedColumnFamily<'cf, FinKey, FinMarker>;

/// One decided BFT height as the database holds it.
pub struct StoredDecision {
    pub block: TFC,
    pub fat_pointer: FatPointerToTFC,
    pub proposal_sigs: Vec<TMSig>,
    pub valid_round: Option<i64>,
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

    fn bft_proposal_sigs_by_height_cf(&self) -> BftProposalSigsByHeightCf<'_> {
        BftProposalSigsByHeightCf::new(&self.db, BFT_PROPOSAL_SIGS_BY_HEIGHT)
            .expect("column family was created when database was created")
    }

    fn crosslink_bft_dropped_cf(&self) -> CrosslinkBftDroppedCf<'_> {
        CrosslinkBftDroppedCf::new(&self.db, CROSSLINK_BFT_DROPPED)
            .expect("column family was created when database was created")
    }

    fn tenderlink_wal_by_height_cf(&self) -> TenderlinkWalByHeightCf<'_> {
        TenderlinkWalByHeightCf::new(&self.db, TENDERLINK_WAL_BY_HEIGHT)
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
        self.db.write(batch)
    }

    /// Every conflicting certificate this node keeps, by height then block.
    pub fn bft_conflicting_certificates(&self) -> Vec<(BftHeight, TFCHash, FatPointerToTFC)> {
        self.bft_conflicting_certificates_cf()
            .zs_items_in_range_ordered(..)
            .into_iter()
            .map(|(key, fat_pointer)| (BftHeight(key.height), TFCHash(key.other), fat_pointer.0))
            .collect()
    }

    /// The tenderlink WAL records a node kept in its state from BFT height `from` up, ascending,
    /// before the WAL moved in its seed's directory (`new_network::tenderlink_wal`). The first start that
    /// keeps it there moves them out and clears them here.
    pub fn tenderlink_wal(&self, from: BftHeight) -> Vec<(BftHeight, Vec<u8>)> {
        self.tenderlink_wal_by_height_cf()
            .zs_items_in_range_ordered(from..)
            .into_iter()
            .map(|(height, record)| (height, record.0))
            .collect()
    }

    /// Drops every tenderlink WAL record kept in the state, once they have moved to the WAL file.
    /// Synced to disk before it returns.
    pub fn clear_tenderlink_wal(&self) -> Result<(), rocksdb::Error> {
        let mut batch = DiskWriteBatch::new();
        // zs_delete_range and zs_delete write into the batch and return it; it is committed below.
        let _ = self
            .tenderlink_wal_by_height_cf()
            .with_batch_for_writing(&mut batch)
            .zs_delete_range(&BftHeight(0), &BftHeight(u32::MAX))
            .zs_delete(&BftHeight(u32::MAX));
        self.db.write_synced(batch)
    }

    /// Stores a WAL record in the state, as a node did before the WAL moved in its seed's directory: for
    /// tests of moving it out.
    #[cfg(any(test, feature = "proptest-impl"))]
    pub fn insert_tenderlink_wal(&self, height: BftHeight, record: Vec<u8>) {
        let mut batch = DiskWriteBatch::new();
        let _ = self.tenderlink_wal_by_height_cf().with_batch_for_writing(&mut batch).zs_insert(&height, &TenderlinkWalRecord(record));
        self.db.write_synced(batch).expect("the write succeeds");
    }

    /// The decided BFT chain, ascending from height 0. Stops at the first gap: a crash before
    /// a row lands leaves a short chain, which resumes by re-deciding that height rather than by
    /// loading past the hole. A row is written before its snapshot is durable (the snapshot can
    /// still be only in the non-finalized state), so a loaded row may name a snapshot this state
    /// does not hold; `restore` resumes BFT below the first such row.
    pub fn bft_chain(&self) -> Vec<StoredDecision> {
        let blocks = self.tfc_by_height_cf().zs_items_in_range_ordered(..);
        let fat_pointers = self.bft_fat_pointer_by_height_cf().zs_items_in_range_ordered(..);
        let sigs = self.bft_proposal_sigs_by_height_cf().zs_items_in_range_ordered(..);

        let mut chain = Vec::with_capacity(blocks.len());
        for (i, (height, block)) in blocks.into_iter().enumerate() {
            if BftHeight64::from(height) != BftHeight64::from_index(i) {
                break;
            }
            let Some(fat_pointer) = fat_pointers.get(&height) else { break; };
            let ProposalSignatures(proposal_sigs, valid_round) = sigs.get(&height).cloned().unwrap_or_default();
            chain.push(StoredDecision {
                block: block.0,
                fat_pointer: fat_pointer.0.clone(),
                proposal_sigs,
                valid_round,
            });
        }
        chain
    }

    /// The decided height `height`, or `None` if its block or fat pointer is missing. Read alone,
    /// so a caller walking the chain holds one decision at a time rather than all of them (see
    /// [`Self::bft_chain`], which reads every row at once).
    pub fn bft_decision(&self, height: BftHeight) -> Option<StoredDecision> {
        let block = self.tfc_by_height_cf().zs_get(&height)?;
        let fat_pointer = self.bft_fat_pointer_by_height_cf().zs_get(&height)?;
        let ProposalSignatures(proposal_sigs, valid_round) = self.bft_proposal_sigs_by_height_cf().zs_get(&height).unwrap_or_default();
        Some(StoredDecision { block: block.0, fat_pointer: fat_pointer.0, proposal_sigs, valid_round })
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

        let (blocks, fat_pointers, sigs) =
            (self.tfc_by_height_cf(), self.bft_fat_pointer_by_height_cf(), self.bft_proposal_sigs_by_height_cf());
        let mut decisions = Vec::new();
        let mut bytes = 0usize;
        for height in (from.0..from.0.saturating_add(count)).map(BftHeight) {
            if bytes >= byte_budget {
                break;
            }
            let (Some(block), Some(fat_pointer)) = (blocks.zs_get(&height), fat_pointers.zs_get(&height)) else { break };
            let ProposalSignatures(proposal_sigs, valid_round) = sigs.zs_get(&height).unwrap_or_default();
            let mut size = ByteCount(proposal_sigs.len() * std::mem::size_of::<TMSig>());
            block.0.zcash_serialize(&mut size).expect("counting bytes cannot fail");
            fat_pointer.0.zcash_serialize(&mut size).expect("counting bytes cannot fail");
            bytes += size.0;
            decisions.push(StoredDecision { block: block.0, fat_pointer: fat_pointer.0, proposal_sigs, valid_round });
        }
        decisions
    }

    /// Write one decided BFT height. The roster is not stored: it is recomputed from the bonds
    /// at the block's snapshot on every load.
    pub fn write_bft_decision(
        &self,
        height: BftHeight,
        block: &TFC,
        fat_pointer: &FatPointerToTFC,
        proposal_sigs: &[TMSig],
        valid_round: i64,
    ) -> Result<(), rocksdb::Error> {
        let mut batch = DiskWriteBatch::new();
        // zs_insert writes into the batch and returns it; the batch is committed below.
        let _ = self.tfc_by_height_cf()
            .with_batch_for_writing(&mut batch)
            .zs_insert(&height, &StoredTFC(block.clone()));
        let _ = self.bft_fat_pointer_by_height_cf()
            .with_batch_for_writing(&mut batch)
            .zs_insert(&height, &StoredFatPointer(fat_pointer.clone()));
        let _ = self.bft_proposal_sigs_by_height_cf()
            .with_batch_for_writing(&mut batch)
            .zs_insert(&height, &ProposalSignatures(proposal_sigs.to_vec(), Some(valid_round)));
        self.db.write(batch)
    }

    /// Drops every stored decision from BFT height `from` up, the conflicting certificates kept
    /// for those heights, and the record that this database dropped BFT. One write, synced to
    /// disk before it returns, so a crash leaves all of them or none.
    pub fn drop_bft_decisions_from(&self, from: BftHeight) -> Result<(), rocksdb::Error> {
        let last = BftHeight(u32::MAX);
        let last_conflict = BftConflictKey { height: u32::MAX, other: [0xff; 32] };
        let mut batch = DiskWriteBatch::new();
        // The deletes write into the batch and return it; the batch is committed below.
        let _ = self.tfc_by_height_cf().with_batch_for_writing(&mut batch).zs_delete_range(&from, &last).zs_delete(&last);
        let _ = self.bft_fat_pointer_by_height_cf().with_batch_for_writing(&mut batch).zs_delete_range(&from, &last).zs_delete(&last);
        let _ = self.bft_proposal_sigs_by_height_cf().with_batch_for_writing(&mut batch).zs_delete_range(&from, &last).zs_delete(&last);
        let _ = self
            .bft_conflicting_certificates_cf()
            .with_batch_for_writing(&mut batch)
            .zs_delete_range(&BftConflictKey { height: from.0, other: [0; 32] }, &last_conflict)
            .zs_delete(&last_conflict);
        let _ = self.crosslink_bft_dropped_cf().with_batch_for_writing(&mut batch).zs_delete(&FinKey);
        self.db.write_synced(batch)
    }

    /// The decided-chain block this node could not follow when it dropped BFT, or `None` on a
    /// database that never dropped it. Once written, only [`Self::drop_bft_decisions_from`]
    /// clears it, with the decisions that could not be followed. Short of that only a resync
    /// rejoins BFT (Rule B4 of the Trailing Finality ZIP).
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
        self.db.write(batch)
    }
}
