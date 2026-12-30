//! Decided BFT chain database access and write methods.

use zcash_primitives::bft::{TFC, BftHeight64, TFCHash, FatPointerToTFC, BFT_INFO_SIZE, FAT_POINTER_LEN};

use zebra_chain::block::{self, Height};

use crate::service::finalized_state::{
    disk_db::{DiskDb, DiskWriteBatch, ReadDisk, WriteDisk},
    disk_format::RawBytes,
    disk_format::bft::{BftConflictKey, BftHeight, CertificateKey, StoredProposal, StoredFatPointer},
    disk_format::fin::{FinKey, FinMarker},
    zebra_db::ZebraDb,
    FromDisk, IntoDisk, TypedColumnFamily,
};

/// The name of the decided TFC by BFT height column family. A TFC's row has the digest of its
/// parent's signatures.
pub const BFT_BLOCK_BY_HEIGHT: &str = "bft_block_by_height";

/// The name of the BFT fat pointer by BFT height column family. A height's row is the certificate the
/// next stored TFC commits to, so for every height but the tip all nodes keep the same one: its vote
/// and signers.
pub const BFT_FAT_POINTER_BY_HEIGHT: &str = "bft_fat_pointer_by_height";

/// The signatures of every certificate this node has them of, a TFC's parent's and a PoW block's
/// alike, by the vote and signers. The value is the tagged signatures in roster order. A certificate
/// taken on a proof has no row.
///
/// Nothing deletes a row: until a proof of the whole chain covers a certificate, a prover needs its
/// signatures.
pub const CERTIFICATE_SIGNATURES: &str = "certificate_signatures";

/// The name of the column family recording that this database dropped BFT.
pub const CROSSLINK_BFT_DROPPED: &str = "crosslink_bft_dropped";

/// The certificate of each conflicting quorum this node has seen: one for a block other than the
/// one it decided at that height. Kept as evidence of who signed both.
pub const BFT_CONFLICTING_CERTIFICATES: &str = "bft_conflicting_certificates";

pub type BftConflictingCertificatesCf<'cf> = TypedColumnFamily<'cf, BftConflictKey, StoredFatPointer>;

/// The type for reading the dropped-BFT record. It is one block, as for `fin`, so it reuses that
/// row's key and value types.
pub type CrosslinkBftDroppedCf<'cf> = TypedColumnFamily<'cf, FinKey, FinMarker>;

/// Keys 1 and 2 hold one parked TFC and its certificate. They are outside the
/// decided chain, so peers cannot fetch them as an applied decision. Key 0
/// is the record that BFT was dropped.
#[derive(Clone, Copy, Debug)]
struct BftPendingKey<const N: u8>;

impl<const N: u8> IntoDisk for BftPendingKey<N> {
    type Bytes = [u8; 1];

    fn as_bytes(&self) -> Self::Bytes { [N] }
}

impl<const N: u8> FromDisk for BftPendingKey<N> {
    fn from_bytes(bytes: impl AsRef<[u8]>) -> Self {
        assert_eq!(bytes.as_ref(), [N]);
        Self
    }
}

/// One decided BFT height as the database holds it: its block and its certificate.
pub struct StoredDecision {
    pub block: TFC,
    pub fat_pointer: FatPointerToTFC,
}

impl StoredDecision {
    /// Whether both certificates, its own and its parent's, have their signatures.
    pub fn holds_signatures(&self) -> bool {
        self.fat_pointer.certificate.holds_signatures() && self.block.previous_block_fat_ptr.certificate.holds_signatures()
    }
}

impl DiskWriteBatch {
    /// Keeps the signatures of `pointer`'s certificate, if it has them. Two sets of signatures by the
    /// same signers certify the same, but a TFC has the digest of one: only its parent's set replaces
    /// another.
    pub(crate) fn insert_certificate_signatures(&mut self, db: &DiskDb, pointer: &FatPointerToTFC, replace: bool) {
        let certificate = &pointer.certificate;
        if certificate.is_empty() || !certificate.holds_signatures() {
            return;
        }
        let cf = db.cf_handle(CERTIFICATE_SIGNATURES).expect("column family was created when database was created");
        let key = CertificateKey(pointer.vote_and_signers());
        if !replace && db.zs_contains(&cf, &key) {
            return;
        }
        let mut signatures = Vec::new();
        certificate.write_signatures(&mut signatures).expect("the certificate has its signatures");
        self.zs_insert(&cf, key, RawBytes::new_raw_bytes(signatures));
    }
}

impl ZebraDb {
    fn crosslink_bft_dropped_cf(&self) -> CrosslinkBftDroppedCf<'_> {
        CrosslinkBftDroppedCf::new(&self.db, CROSSLINK_BFT_DROPPED)
            .expect("column family was created when database was created")
    }

    fn pending_block_cf(&self) -> TypedColumnFamily<'_, BftPendingKey<1>, StoredProposal> {
        TypedColumnFamily::new(&self.db, CROSSLINK_BFT_DROPPED)
            .expect("column family was created when database was created")
    }

    fn pending_pointer_cf(&self) -> TypedColumnFamily<'_, BftPendingKey<2>, StoredFatPointer> {
        TypedColumnFamily::new(&self.db, CROSSLINK_BFT_DROPPED)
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

    /// Contiguous, structurally paired decisions for export. Never skip a gap
    /// or decode both entire columns before checking the first pair.
    pub fn bft_chain(&self) -> Vec<StoredDecision> {
        (0..=u32::MAX).map_while(|h| self.bft_decision(BftHeight(h))).collect()
    }

    // Use a fallible decoder for the historical columns. A damaged value must
    // not panic the sync thread before it can request a verified replacement.
    fn decision_bytes(&self, column: &str) -> TypedColumnFamily<'_, BftHeight, RawBytes> {
        TypedColumnFamily::new(&self.db, column).expect("decision columns exist")
    }

    /// `pointer` with its certificate's signatures if this node has them. A row that does not read as
    /// one signature for each signer, or not as the ones `pointer` has the digest of, is as good as
    /// none. Nothing here checks the signatures themselves.
    pub(crate) fn with_stored_signatures(&self, mut pointer: FatPointerToTFC) -> FatPointerToTFC {
        if pointer.certificate.holds_signatures() {
            return pointer;
        }
        let cf = self.db.cf_handle(CERTIFICATE_SIGNATURES).expect("column family was created when database was created");
        let row: Option<RawBytes> = self.db.zs_get(&cf, &CertificateKey(pointer.vote_and_signers()));
        if let Some(row) = row {
            let mut signatures = row.raw_bytes().as_slice();
            if let (Ok(certificate), true) = (pointer.certificate.read_signatures(&mut signatures), signatures.is_empty()) {
                pointer.certificate = certificate;
            }
        }
        pointer
    }

    /// The fat pointer with this vote and these signers, with its signatures, if this node has them.
    pub fn certificate_with_signatures(&self, vote_and_signers: &[u8; FAT_POINTER_LEN]) -> Option<FatPointerToTFC> {
        let pointer = self.with_stored_signatures(FatPointerToTFC::from_vote_and_signers(vote_and_signers));
        pointer.certificate.holds_signatures().then_some(pointer)
    }

    // The parent's certificate comes out without its signatures.
    fn stored_tfc(&self, height: BftHeight) -> Option<(TFC, usize)> {
        let bytes = self.decision_bytes(BFT_BLOCK_BY_HEIGHT).zs_get(&height)?;
        let block = TFC::from_canonical_bytes(bytes.raw_bytes())?;
        (block.height == height && !block.headers.is_empty()).then_some((block, bytes.raw_bytes().len()))
    }

    // Without the signatures.
    fn stored_pointer(&self, height: BftHeight) -> Option<FatPointerToTFC> {
        let bytes = self.decision_bytes(BFT_FAT_POINTER_BY_HEIGHT).zs_get(&height)?;
        let pointer = FatPointerToTFC::from_vote_and_signers(bytes.raw_bytes().as_slice().try_into().ok()?);
        let vote = pointer.get_vote_template();
        (vote.typ && vote.height == BftHeight64::from(height)).then_some(pointer)
    }

    /// Distinguish a clean end from a torn pair, unreadable value or hole below later rows.
    pub(crate) fn bft_history_from(&self, height: BftHeight) -> bool {
        [BFT_BLOCK_BY_HEIGHT, BFT_FAT_POINTER_BY_HEIGHT].into_iter()
            .any(|column| self.decision_bytes(column).zs_next_key_value_from(&height).is_some())
    }

    /// A peer can supply the missing certificate or body, but cannot choose a different history: the
    /// TFC is the one this database names, and `fat_pointer` is the certificate a readable successor
    /// commits to.
    pub(crate) fn bft_repair_matches(&self, height: BftHeight, hash: TFCHash, fat_pointer: &FatPointerToTFC) -> bool {
        let successor = height.0.checked_add(1).and_then(|n| self.stored_tfc(BftHeight(n)))
            .map(|(block, _)| block.previous_block_fat_ptr);
        let expected = self.stored_tfc(height).map(|(block, _)| block.blake3_hash())
            .or_else(|| successor.as_ref().map(|parent| parent.points_at_block_hash()))
            .or_else(|| self.stored_pointer(height).map(|pointer| pointer.points_at_block_hash()));
        expected == Some(hash)
            && fat_pointer.points_at_block_hash() == hash
            && successor.is_none_or(|parent| parent.is_same(fat_pointer))
    }

    /// Read a complete, structurally linked pair. A recovery caller must also
    /// check [`Self::bft_history_from`] before treating `None` as the tip. Both certificates have
    /// their signatures if this node has them.
    pub fn bft_decision(&self, height: BftHeight) -> Option<StoredDecision> {
        self.stored_pair(height, true).map(|(pair, _)| pair)
    }

    // The columns use the network encodings. Reuse their checked lengths
    // when limiting replies rather than serializing the whole answer again.
    fn stored_pair(&self, height: BftHeight, signatures: bool) -> Option<(StoredDecision, usize)> {
        let (mut block, block_bytes) = self.stored_tfc(height)?;
        let mut fat_pointer = self.stored_pointer(height)?;
        if fat_pointer.points_at_block_hash() != block.blake3_hash() {
            return None;
        }
        let mut pointer_bytes = FAT_POINTER_LEN;
        if signatures {
            block.previous_block_fat_ptr = self.with_stored_signatures(block.previous_block_fat_ptr);
            fat_pointer = self.with_stored_signatures(fat_pointer);
            if fat_pointer.certificate.holds_signatures() {
                pointer_bytes = BFT_INFO_SIZE + fat_pointer.certificate.serialized_size();
            }
        }
        Some((StoredDecision { block, fat_pointer }, block_bytes + pointer_bytes))
    }

    /// Up to `count` decided heights from `from` on, ascending, stopping at the first gap like
    /// [`Self::bft_chain`]: what a peer catching up asks for. Read one height at a time, and no
    /// further once the decisions read reach `byte_budget` (the last one may cross it), so a
    /// request costs what its answer can carry, not `count` reads. `signatures`: whether to read them.
    pub fn bft_decisions(&self, from: BftHeight, count: u32, byte_budget: usize, signatures: bool) -> Vec<StoredDecision> {
        let mut decisions = Vec::new();
        let mut bytes = 0usize;
        for height in (from.0..=u32::MAX).take(count as usize).map(BftHeight) {
            if bytes >= byte_budget {
                break;
            }
            let Some((pair, size)) = self.stored_pair(height, signatures) else { break };
            bytes = bytes.saturating_add(size);
            decisions.push(pair);
        }
        decisions
    }

    /// Write one decided BFT height, and the certificate the TFC commits to for its parent as the
    /// parent's. The one stored there until then may have other signers: each node's tip has the
    /// quorum that node saw.
    /// The roster is not stored: it is recomputed from the bonds at the block's snapshot on every
    /// load.
    pub fn write_bft_decision(&self, height: BftHeight, block: &TFC, fat_pointer: &FatPointerToTFC) -> Result<(), rocksdb::Error> {
        let mut batch = DiskWriteBatch::new();
        // Each writes into the batch and returns it; the batch is committed below.
        let _ = self.decision_bytes(BFT_BLOCK_BY_HEIGHT)
            .with_batch_for_writing(&mut batch)
            .zs_insert(&height, &RawBytes::new_raw_bytes(block.zcash_serialize_to_vec().expect("writing to a Vec does not fail")));
        self.write_bft_pointer(&mut batch, height, fat_pointer);
        if let Some(parent_height) = height.0.checked_sub(1).map(BftHeight) {
            self.write_bft_pointer(&mut batch, parent_height, &block.previous_block_fat_ptr);
        }
        // Only the exact parked TFC may clear its warning. Clearing it and
        // storing the decision are one durable transition.
        if self.bft_pending().is_some_and(|id| id == (height, block.blake3_hash())) {
            let _ = self.pending_block_cf().with_batch_for_writing(&mut batch).zs_delete(&BftPendingKey);
            let _ = self.pending_pointer_cf().with_batch_for_writing(&mut batch).zs_delete(&BftPendingKey);
        }
        // Persist the decision and certificate together before publishing the decided tip.
        self.db.write_synced(batch)
    }

    fn write_bft_pointer(&self, batch: &mut DiskWriteBatch, height: BftHeight, fat_pointer: &FatPointerToTFC) {
        let _ = self.decision_bytes(BFT_FAT_POINTER_BY_HEIGHT)
            .with_batch_for_writing(batch)
            .zs_insert(&height, &RawBytes::new_raw_bytes(fat_pointer.vote_and_signers().to_vec()));
        batch.insert_certificate_signatures(&self.db, fat_pointer, true);
    }

    /// Calls `visit` with every decided TFC this database stores and can read.
    pub(crate) fn for_each_bft_tfc(&self, mut visit: impl FnMut(&TFC)) {
        for (height, bytes) in self.decision_bytes(BFT_BLOCK_BY_HEIGHT).zs_forward_range_iter(..) {
            if let Some(block) = TFC::from_canonical_bytes(bytes.raw_bytes()).filter(|block| block.height == height) {
                visit(&block);
            }
        }
    }

    /// Deletes every decision from `from` up with the conflicting certificates there, the record
    /// that BFT was dropped, and the parked decision if it is at `from` or above, in one durable
    /// write. The certificates' signatures stay: PoW blocks cite the same certificates.
    pub(crate) fn drop_bft_decisions_from(&self, from: BftHeight) -> Result<(), rocksdb::Error> {
        let mut batch = DiskWriteBatch::new();
        let end = BftHeight(u32::MAX);
        for column in [BFT_BLOCK_BY_HEIGHT, BFT_FAT_POINTER_BY_HEIGHT] {
            // Each writes into the batch and returns it; the batch is committed below.
            let _ = self.decision_bytes(column)
                .with_batch_for_writing(&mut batch)
                .zs_delete_range(&from, &end)
                .zs_delete(&end);
        }
        let _ = self.bft_conflicting_certificates_cf()
            .with_batch_for_writing(&mut batch)
            .zs_delete_range(
                &BftConflictKey { height: from.0, other: [0; 32] },
                &BftConflictKey { height: end.0, other: [0xff; 32] },
            );
        let _ = self.crosslink_bft_dropped_cf().with_batch_for_writing(&mut batch).zs_delete(&FinKey);
        if self.bft_pending().is_some_and(|(height, _)| height >= from) {
            let _ = self.pending_block_cf().with_batch_for_writing(&mut batch).zs_delete(&BftPendingKey);
            let _ = self.pending_pointer_cf().with_batch_for_writing(&mut batch).zs_delete(&BftPendingKey);
        }
        self.db.write_synced(batch)
    }

    /// The decided-chain block this node could not follow when it dropped BFT, or `None` on a
    /// database that has not dropped it. A restart keeps it (Rule B4 of the Trailing Finality
    /// ZIP); only [`Self::drop_bft_decisions_from`] clears it.
    pub fn crosslink_bft_dropped(&self) -> Option<(Height, block::Hash)> {
        self.crosslink_bft_dropped_cf().zs_get(&FinKey).map(|m| (m.height, m.hash))
    }

    /// The exact unresolved certified TFC, recorded before it is parked in
    /// memory. Recovery pauses BFT output until that TFC is stored.
    pub fn bft_pending(&self) -> Option<(BftHeight, TFCHash)> {
        self.pending_block_cf().zs_get(&BftPendingKey)
            .map(|stored| (stored.0.height, stored.0.blake3_hash()))
    }

    /// Restore the original decision so the sync loop can retry validation and
    /// request its missing snapshot without starting a signer to rediscover it.
    pub fn bft_pending_decision(&self) -> Option<StoredDecision> {
        let block = self.pending_block_cf().zs_get(&BftPendingKey)?.0;
        let fat_pointer = self.pending_pointer_cf().zs_get(&BftPendingKey)
            .expect("the parked TFC and certificate were written together").0;
        assert_eq!(fat_pointer.points_at_block_hash(), block.blake3_hash(),
            "the saved parked certificate must name the saved TFC");
        Some(StoredDecision { block, fat_pointer })
    }

    /// Sync a parked decision before its missing branch can establish a conflict. Only tenderlink's
    /// own decisions park, and they have their signatures.
    pub fn write_bft_pending(&self, block: &TFC, pointer: &FatPointerToTFC) -> Result<(), rocksdb::Error> {
        let mut batch = DiskWriteBatch::new();
        let _ = self.pending_block_cf()
            .with_batch_for_writing(&mut batch)
            .zs_insert(&BftPendingKey, &StoredProposal(block.clone()));
        let _ = self.pending_pointer_cf()
            .with_batch_for_writing(&mut batch)
            .zs_insert(&BftPendingKey, &StoredFatPointer(pointer.clone()));
        self.db.write_synced(batch)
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
