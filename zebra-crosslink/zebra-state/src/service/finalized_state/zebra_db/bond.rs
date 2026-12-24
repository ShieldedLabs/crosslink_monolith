//! Bond database access and write methods.

use std::collections::{HashMap, HashSet};

use zcash_primitives::{bft::{hot_key::{HotKeyCertificate, PublishedHotKey}, FinalizerAddress, PubKeyID}, transaction::{StakingAction, TxId}};
use zebra_chain::{amount::{Amount, NonNegative}, block, block::Height};

use crate::{
    request::FinalizedBlock,
    service::finalized_state::{
        disk_db::{DiskDb, DiskWriteBatch, WriteDisk},
        disk_format::{AggregatedStakes, BondKey, BondStatus, Bond, HotKeyVersion, SnapshotHotKey, TransactionLocation},
        zebra_db::ZebraDb,
        TypedColumnFamily,
    },
    BoxError,
};

/// The name of the bond by key column family.
pub const BOND_BY_KEY: &str = "bond_by_key";

/// The name of the bond status by key column family.
pub const BOND_STATUS_BY_KEY: &str = "bond_status_by_key";

/// The name of the aggregated stakes by hash column family.
pub const AGGREGATED_STAKES_BY_HASH: &str = "aggregated_stakes_by_hash";

/// The name of the finalizer reward bank column family: finalizer key -> unconverted
/// commission. Only keys that have ever earned commission have a row.
pub const FINALIZER_REWARD_BY_KEY: &str = "finalizer_reward_by_key";

/// The type for reading bonds from the database.
pub type BondByKeyCf<'cf> = TypedColumnFamily<'cf, BondKey, Bond>;

/// The type for reading bond status from the database.
pub type BondStatusByKeyCf<'cf> = TypedColumnFamily<'cf, BondKey, BondStatus>;

/// The type for reading aggregated stakes from the database.
pub type AggregatedStakesByHashCf<'cf> = TypedColumnFamily<'cf, block::Hash, AggregatedStakes>;

/// The type for reading finalizer reward banks from the database.
pub type FinalizerRewardByKeyCf<'cf> = TypedColumnFamily<'cf, PubKeyID, Amount<NonNegative>>;

/// The name of the last conversion column family: finalizer -> the txid of the last conversion of
/// its rewards, which its next conversion must name. Only finalizers that have converted have a
/// row, and a row is never deleted: it outlives an emptied bank.
pub const FINALIZER_LAST_CONVERSION_BY_KEY: &str = "finalizer_last_conversion_by_key";

/// The type for reading finalizers' last conversions from the database.
pub type FinalizerLastConversionByKeyCf<'cf> = TypedColumnFamily<'cf, PubKeyID, TxId>;

/// The name of the finalizer address column family: identity -> the first [`FinalizerAddress`]
/// a committed staking action named it by.
///
/// An identity cannot be turned into an address: the address carries the intent secret `r`, which
/// the identity commits to by hash and only the cold seed gives. So the only honest source of an
/// address is one the chain already carried, in a `Create` target or either end
/// of a `Redelegate`. An address whose stamp passes names exactly one identity on the
/// chain, so the first one seen is kept and rows are never rewritten or deleted.
pub const FINALIZER_ADDRESS_BY_KEY: &str = "finalizer_address_by_key";

/// The name of the finalizer hot key column family: identity -> the hot key and version its
/// newest published certificate names. Only identities that have published one have a row; a
/// row is replaced only by a higher version, and never deleted.
pub const FINALIZER_HOT_KEY_BY_ID: &str = "finalizer_hot_key_by_id";

/// The type for reading finalizer hot keys from the database.
pub type FinalizerHotKeyByIdCf<'cf> = TypedColumnFamily<'cf, PubKeyID, PublishedHotKey>;

/// The name of the hot-key certificate column family: (identity, version) -> the certificate that
/// put the identity's newest finalized hot key in force, one row per identity. A finalized
/// certificate of a higher version replaces the row; until then the certificates above it are in
/// the non-finalized blocks that carry them. Nothing in consensus reads it: it is kept for evidence
/// an operator exports.
pub const FINALIZER_HOT_KEY_CERTIFICATE_BY_ID_VERSION: &str = "finalizer_hot_key_certificate_by_id_version";

/// The type for reading hot-key certificates from the database.
pub type FinalizerHotKeyCertificateByIdVersionCf<'cf> = TypedColumnFamily<'cf, HotKeyVersion, HotKeyCertificate>;

/// The type for reading finalizer addresses from the database.
pub type FinalizerAddressByKeyCf<'cf> = TypedColumnFamily<'cf, PubKeyID, FinalizerAddress>;

/// The finalizer addresses a staking action carries: Create's target, and Redelegate's
/// destination and source. Consensus checks each one's stamp, but they are unchecked data here;
/// callers check before trusting one.
pub(crate) fn staking_action_finalizer_addresses(
    action: &StakingAction,
) -> [Option<FinalizerAddress>; 2] {
    [action.target_finalizer_address(), action.from_finalizer_address()]
}

impl ZebraDb {
    // Column family convenience methods

    /// Returns a typed handle to the bond by key column family.
    pub(crate) fn bond_by_key_cf(&self) -> BondByKeyCf<'_> {
        BondByKeyCf::new(&self.db, BOND_BY_KEY)
            .expect("column family was created when database was created")
    }

    /// Returns a typed handle to the bond status by key column family.
    pub(crate) fn bond_status_by_key_cf(&self) -> BondStatusByKeyCf<'_> {
        BondStatusByKeyCf::new(&self.db, BOND_STATUS_BY_KEY)
            .expect("column family was created when database was created")
    }

    /// Returns a typed handle to the aggregated stakes by hash column family.
    pub(crate) fn aggregated_stakes_by_hash_cf(&self) -> AggregatedStakesByHashCf<'_> {
        AggregatedStakesByHashCf::new(&self.db, AGGREGATED_STAKES_BY_HASH)
            .expect("column family was created when database was created")
    }

    /// Returns a typed handle to the finalizer reward by key column family.
    pub(crate) fn finalizer_reward_by_key_cf(&self) -> FinalizerRewardByKeyCf<'_> {
        FinalizerRewardByKeyCf::new(&self.db, FINALIZER_REWARD_BY_KEY)
            .expect("column family was created when database was created")
    }

    /// The txid of the last conversion of a finalizer's rewards in the finalized state, or
    /// [`TxId::NULL`] if it has none.
    pub fn finalizer_last_conversion(&self, finalizer: &PubKeyID) -> TxId {
        FinalizerLastConversionByKeyCf::new(&self.db, FINALIZER_LAST_CONVERSION_BY_KEY)
            .expect("column family was created when database was created")
            .zs_get(finalizer)
            .unwrap_or(TxId::NULL)
    }

    /// Returns a typed handle to the finalizer address by key column family.
    pub(crate) fn finalizer_address_by_key_cf(&self) -> FinalizerAddressByKeyCf<'_> {
        FinalizerAddressByKeyCf::new(&self.db, FINALIZER_ADDRESS_BY_KEY)
            .expect("column family was created when database was created")
    }

    /// Returns a typed handle to the finalizer hot key column family.
    pub(crate) fn finalizer_hot_key_by_id_cf(&self) -> FinalizerHotKeyByIdCf<'_> {
        FinalizerHotKeyByIdCf::new(&self.db, FINALIZER_HOT_KEY_BY_ID)
            .expect("column family was created when database was created")
    }

    /// The hot key an identity's newest finalized certificate published, if any.
    pub fn finalizer_hot_key(&self, identity: &PubKeyID) -> Option<PublishedHotKey> {
        self.finalizer_hot_key_by_id_cf().zs_get(identity)
    }

    /// The finalized certificate that put `identity`'s hot key of `key_version` in force, if that
    /// is still the identity's newest finalized one.
    pub fn finalizer_hot_key_certificate(&self, identity: PubKeyID, key_version: u64) -> Option<HotKeyCertificate> {
        FinalizerHotKeyCertificateByIdVersionCf::new(&self.db, FINALIZER_HOT_KEY_CERTIFICATE_BY_ID_VERSION)
            .expect("column family was created when database was created")
            .zs_get(&HotKeyVersion(identity, key_version))
    }

    /// Every published hot key: what the decided BFT chain names before it has a tip.
    pub fn all_finalizer_hot_keys(&self) -> Vec<(PubKeyID, PublishedHotKey)> {
        self.finalizer_hot_key_by_id_cf()
            .zs_items_in_range_ordered(..)
            .into_iter()
            .collect()
    }

    /// The [`FinalizerAddress`] of an identity, if a finalized staking action has named it by
    /// one. `None` means no finalized block has revealed the identity's address; it can never be
    /// derived from the identity alone.
    pub fn finalizer_address(&self, finalizer: &PubKeyID) -> Option<FinalizerAddress> {
        self.finalizer_address_by_key_cf().zs_get(finalizer)
    }

    /// Every indexed finalizer address, in identity order. Used by format checks and tests.
    pub fn all_finalizer_addresses(&self) -> Vec<(PubKeyID, FinalizerAddress)> {
        self.finalizer_address_by_key_cf()
            .zs_items_in_range_ordered(..)
            .into_iter()
            .collect()
    }

    /// A finalizer's unconverted commission in the finalized state; zero if it has none.
    pub fn finalizer_reward(&self, finalizer: &PubKeyID) -> u64 {
        self.finalizer_reward_by_key_cf()
            .zs_get(finalizer)
            .map(|a| a.into())
            .unwrap_or(0)
    }

    /// Every finalizer reward bank, used to seed a non-finalized chain.
    pub fn all_finalizer_rewards(&self) -> Vec<(PubKeyID, u64)> {
        self.finalizer_reward_by_key_cf()
            .zs_items_in_range_ordered(..)
            .into_iter()
            .map(|(key, amount)| (key, amount.into()))
            .collect()
    }

    // Read bond methods

    /// Returns the [`Bond`] for a bond key, if it is in the finalized state.
    pub fn bond(&self, bond_key: &BondKey) -> Option<Bond> {
        self.bond_by_key_cf().zs_get(bond_key)
    }

    /// Returns the [`BondStatus`] for a bond key, if it is in the finalized state.
    pub fn bond_status(&self, bond_key: &BondKey) -> Option<BondStatus> {
        self.bond_status_by_key_cf().zs_get(bond_key)
    }

    /// Returns the [`Bond`] and [`BondStatus`] for a bond key,
    /// if it is in the finalized state.
    pub fn bond_with_status(
        &self,
        bond_key: &BondKey,
    ) -> Option<(Bond, BondStatus)> {
        let bond = self.bond(bond_key)?;
        let status = self.bond_status(bond_key)?;
        Some((bond, status))
    }

    /// Returns true if a bond with the given key exists and is active.
    pub fn is_bond_active(&self, bond_key: &BondKey) -> bool {
        self.bond_status(bond_key)
            .map(|status| status.is_active())
            .unwrap_or(false)
    }

    /// Returns an iterator over all active bond keys and their data.
    ///
    /// This is used to:
    /// - Apply rewards in finalized state
    /// - Count active bonds when validating non-finalized blocks
    pub fn active_bonds(&self) -> impl Iterator<Item = (BondKey, Bond)> + '_ {
        self.all_bonds()
            .filter(|(_key, _bond, status)| status.is_active())
            .map(|(key, bond, _status)| (key, bond))
    }

    /// Returns the count of active bonds in finalized state.
    pub fn active_bond_count(&self) -> usize {
        self.active_bonds().count()
    }

    /// Returns an iterator over all bond keys, their data, and their status.
    ///
    /// Used to initialize the non-finalized chain's bonds HashMap.
    pub fn all_bonds(&self) -> impl Iterator<Item = (BondKey, Bond, BondStatus)> + '_ {
        let bond_status_cf = self.bond_status_by_key_cf();
        let bond_cf = self.bond_by_key_cf();

        bond_status_cf
            .zs_items_in_range_ordered(..)
            .into_iter()
            .filter_map(move |(key, status)| {
                let bond = bond_cf.zs_get(&key)?;
                Some((key, bond, status))
            })
    }

    /// Returns the aggregated stakes snapshot for a finalized block hash, if available.
    pub fn aggregated_stakes(&self, hash: &block::Hash) -> Option<Vec<(PubKeyID, u64)>> {
        self.aggregated_stakes_by_hash_cf()
            .zs_get(hash)
            .map(|a| a.0)
    }

    /// The aggregated stakes snapshot for a finalized block hash with the hot keys it names.
    pub fn aggregated_snapshot(&self, hash: &block::Hash) -> Option<AggregatedStakes> {
        self.aggregated_stakes_by_hash_cf().zs_get(hash)
    }

}


/// Sum active bonds by target finalizer, then add each finalizer's own reward bank (a virtual
/// bond on itself).
///
/// The one definition of the validator set at a block. The finalized path builds its inputs from
/// the database plus the committing batch's own writes; `Chain` builds them from the bond state
/// it carries along its own branch. Both add up here, so a roster read answers the same on
/// either side of the finalized tip.
pub(crate) fn aggregate_stakes(
    active_bonds: impl IntoIterator<Item = (PubKeyID, u64)>,
    banks: impl IntoIterator<Item = (PubKeyID, u64)>,
) -> Vec<(PubKeyID, u64)> {
    let mut stakes_by_finalizer: HashMap<PubKeyID, u64> = HashMap::new();
    for (finalizer, amount) in active_bonds {
        *stakes_by_finalizer.entry(finalizer).or_insert(0) += amount;
    }
    for (finalizer, bank) in banks {
        if bank != 0 {
            *stakes_by_finalizer.entry(finalizer).or_insert(0) += bank;
        }
    }
    stakes_by_finalizer.into_iter().collect()
}

/// The hot key each finalizer in `stakes` has in force, by `hot_key_of`, in finalizer order: the
/// hot-key part of a snapshot. Both sides of the finalized tip build it here, as they build the
/// stakes with [`aggregate_stakes`].
///
/// Finalizers with a usable key rank by stake and then identity, both descending (the roster's
/// order, `tenderlink_roster_for`). The first `2 * active_roster_max_n` of them keep their key;
/// every other keyed one keeps its key's version alone ([`SnapshotHotKey`]). The row depends on
/// the chain alone, never on a node's slash fork schedule, so every node writes the same row for a
/// block. A roster built from it seats only finalizers whose key it keeps, and so is the one the
/// keys of every staked finalizer would give, while slash forks leave out at most
/// `active_roster_max_n` of those first `2 * active_roster_max_n`.
pub(crate) fn snapshot_hot_keys(
    stakes: &[(PubKeyID, u64)],
    hot_key_of: impl Fn(&PubKeyID) -> Option<PublishedHotKey>,
    active_roster_max_n: usize,
) -> Vec<(PubKeyID, SnapshotHotKey)> {
    let mut keyed: Vec<(PubKeyID, u64, PublishedHotKey)> = stakes
        .iter()
        .filter_map(|&(finalizer, stake)| Some((finalizer, stake, hot_key_of(&finalizer)?)))
        .collect();
    // Usable keys first, each part by stake and then identity, both descending: the kept keys are
    // the first of them.
    keyed.sort_by_key(|(finalizer, stake, published)| {
        std::cmp::Reverse((zcash_primitives::bft::hot_key::hot_key_is_usable(&published.hot_key), *stake, *finalizer))
    });
    let kept = 2 * active_roster_max_n;
    let mut hot_keys: Vec<(PubKeyID, SnapshotHotKey)> = keyed
        .into_iter()
        .enumerate()
        .map(|(rank, (finalizer, _, published))| {
            let seated = rank < kept && zcash_primitives::bft::hot_key::hot_key_is_usable(&published.hot_key);
            let hot_key = if seated { SnapshotHotKey::Kept(published) } else { SnapshotHotKey::VersionOnly { key_version: published.key_version } };
            (finalizer, hot_key)
        })
        .collect();
    hot_keys.sort_by_key(|(finalizer, _)| *finalizer);
    hot_keys
}

/// The last value a block's batch writes per bond key, per bond column family.
///
/// [`DiskWriteBatch::prepare_aggregated_stakes_batch`] lays these over the database's
/// bond set to see the post-block bond state before the batch is written. The snapshot
/// must ride in the same batch as the block itself: written separately, a process death
/// between the two writes leaves a committed block with no stakes row, permanently.
#[derive(Default)]
pub struct BondBatchOverlay {
    bonds: HashMap<BondKey, Bond>,
    statuses: HashMap<BondKey, BondStatus>,
    /// Post-block bank balance of every finalizer this block touched.
    banks: HashMap<PubKeyID, u64>,
    /// The hot key each identity this block published a certificate for has after it.
    hot_keys: HashMap<PubKeyID, PublishedHotKey>,
}

impl DiskWriteBatch {
    /// Index the finalizer addresses carried by `actions` (one finalized block's staking
    /// actions, in block order) into [`FINALIZER_ADDRESS_BY_KEY`].
    ///
    /// Keeps the first address per identity: identities already in the database, or already
    /// indexed earlier in `actions`, are skipped. Each address's stamp is checked on the
    /// database's chain before it is written, under the identity it names there, so
    /// checkpoint-verified blocks (which skip the transaction checks) can never plant one that
    /// fails it.
    pub fn prepare_finalizer_addresses_batch(
        &mut self,
        db: &ZebraDb,
        actions: impl IntoIterator<Item = impl std::borrow::Borrow<StakingAction>>,
    ) {
        let finalizer_address_by_key_cf = db.db.cf_handle(FINALIZER_ADDRESS_BY_KEY).unwrap();
        let mut indexed: HashSet<PubKeyID> = HashSet::new();
        let chain_id = db.network().genesis_hash().0;

        for address in actions
            .into_iter()
            .flat_map(|action| staking_action_finalizer_addresses(std::borrow::Borrow::borrow(&action)))
            .flatten()
        {
            let Some(key) = address.checked_identity(&chain_id) else {
                continue;
            };
            if indexed.contains(&key) || db.finalizer_address(&key).is_some() {
                continue;
            }
            indexed.insert(key);
            self.zs_insert(&finalizer_address_by_key_cf, key, address);
        }
    }

    /// Prepare the bond writes for `finalized.block` into this batch, and
    /// return the overlay of those writes for the stakes snapshot.
    ///
    /// # Errors
    ///
    /// - Returns an error if any bond operation is invalid.
    pub fn prepare_bonds_batch(
        &mut self,
        db: &ZebraDb,
        finalized: &FinalizedBlock,
        height: &Height,
    ) -> Result<BondBatchOverlay, BoxError> {
        // Process transactions to update bond state
        use zcash_primitives::transaction::StakingActionKind;

        // Also serves the in-block role of `bonds_created_in_block`: rewards and
        // redelegates must see bonds created or modified earlier in this same block,
        // which aren't in the DB yet.
        let mut overlay = BondBatchOverlay::default();
        // Finalizer banks this block changes (ConvertFinalizerReward debits, commission credits),
        // read once from the db and written once at the end.
        // A slash empties its finalizers' banks before the block's staking actions and
        // commissions, as the non-finalized state does, so they start from zero.
        let mut banks: HashMap<PubKeyID, u64> = finalized.bank_burns.iter().map(|finalizer| (*finalizer, 0)).collect();
        let chain_id = db.network().genesis_hash().0;

        self.prepare_finalizer_addresses_batch(
            db,
            finalized.block.transactions.iter().filter_map(|tx| tx.staking_action()),
        );

        // Iterate through all transactions in the block
        for (transaction_index, transaction) in finalized.block.transactions.iter().enumerate() {
            // Check if transaction has a staking action
            if let Some(staking_action) = transaction.staking_action() {
                let bond_key = staking_action.bond_key();
                let transaction_location =
                    TransactionLocation::from_usize(*height, transaction_index);

                match staking_action.kind() {
                    StakingActionKind::Create => {
                        // Extract bond data
                        let amount = Amount::try_from(staking_action.amount_zats())?;
                        let target_finalizer = staking_action.target_finalizer(&chain_id);

                        let bond =
                            Bond::new(amount, target_finalizer, transaction_location);

                        // Insert new bond
                        self.prepare_new_bond(&db.db, bond_key, bond, &mut overlay);
                    }
                    StakingActionKind::Unbond => {
                        // Mark bond as unbonding
                        self.prepare_unbonding_bond(&db.db, db, bond_key, transaction_location, &mut overlay)?;
                    }
                    StakingActionKind::Withdraw => {
                        // Mark bond as withdrawn
                        self.prepare_withdrawn_bond(&db.db, db, bond_key, transaction_location, &mut overlay)?;
                    }
                    StakingActionKind::Redelegate => {
                        // Update the bond's target_finalizer
                        let new_target = staking_action.target_finalizer(&chain_id);
                        self.prepare_redelegated_bond(
                            &db.db,
                            db,
                            bond_key,
                            new_target,
                            &mut overlay,
                        )?;
                    }
                    StakingActionKind::ConvertFinalizerReward => {
                        let finalizer = staking_action.target_finalizer(&chain_id);
                        let amount_zats = staking_action.amount_zats();
                        let bank = banks.entry(finalizer).or_insert_with(|| db.finalizer_reward(&finalizer));
                        *bank = bank.checked_sub(amount_zats).ok_or_else(|| {
                            format!("finalizer {} bank cannot cover conversion of {amount_zats}", finalizer)
                        })?;

                        let bond = Bond::new(Amount::try_from(amount_zats)?, finalizer, transaction_location);
                        self.prepare_new_bond(&db.db, bond_key, bond, &mut overlay);
                        let last_conversion_cf = db.db.cf_handle(FINALIZER_LAST_CONVERSION_BY_KEY).unwrap();
                        self.zs_insert(&last_conversion_cf, finalizer, TxId::from(transaction.hash()));
                    }
                    StakingActionKind::PublishHotKey => {
                        let certificate = staking_action.hot_key_certificate().expect("the kind is PublishHotKey");
                        self.prepare_hot_key_certificate_batch(db, certificate, &mut overlay);
                    }
                    StakingActionKind::Null => {}
                }

                if staking_action.spends().is_some() {
                    let mut bond = overlay.bonds.get(&bond_key).cloned()
                        .or_else(|| db.bond(&bond_key))
                        .ok_or_else(|| format!("bond {} not found for a spent bond txid", bond_key))?;
                    bond.bond_txid = Some(zcash_primitives::transaction::TxId::from(transaction.hash()));
                    overlay.bonds.insert(bond_key, bond);
                    let bond_by_key_cf = db.db.cf_handle(BOND_BY_KEY).unwrap();
                    self.zs_insert(&bond_by_key_cf, bond_key, bond);
                }
            }
        }

        // Credit this block's commissions, then write every bank this block touched.
        for (finalizer, commission) in &finalized.finalizer_rewards {
            let bank = banks.entry(*finalizer).or_insert_with(|| db.finalizer_reward(finalizer));
            *bank += commission;
        }
        let finalizer_reward_by_key_cf = db.db.cf_handle(FINALIZER_REWARD_BY_KEY).unwrap();
        for (finalizer, bank) in &banks {
            self.zs_insert(&finalizer_reward_by_key_cf, *finalizer, Amount::<NonNegative>::try_from(*bank)?);
        }
        overlay.banks = banks;

        // Apply bond rewards accumulated in the non-finalized state
        let bond_by_key_cf = db.db.cf_handle(BOND_BY_KEY).unwrap();
        for (bond_key, reward_amount) in &finalized.bond_rewards {
            // Get current bond from bonds modified in this block first, then fall back to DB.
            // This ensures we use the updated bond if it was redelegated/created in this block.
            let bond_opt = overlay.bonds.get(bond_key).cloned()
                .or_else(|| db.bond(bond_key));

            if let Some(mut bond) = bond_opt {
                // Add reward to bond amount
                bond.amount = (bond.amount + Amount::try_from(*reward_amount as i64)?)?;
                // Write updated bond back
                overlay.bonds.insert(*bond_key, bond.clone());
                self.zs_insert(&bond_by_key_cf, *bond_key, bond);
            }
        }

        // Persist slash burns applied to this block in the non-finalized state. The
        // burns land before the block's staking actions and reward, but no action or
        // reward above touches a burned bond, so writing them last is equivalent.
        let bond_status_by_key_cf = db.db.cf_handle(BOND_STATUS_BY_KEY).unwrap();
        for bond_key in &finalized.bond_burns {
            overlay.statuses.insert(*bond_key, BondStatus::Burned);
            self.zs_insert(&bond_status_by_key_cf, *bond_key, BondStatus::Burned);
        }

        Ok(overlay)
    }

    /// Puts `certificate`'s hot key in force for its identity, in this batch with its earlier
    /// writes (`overlay`): the identity's published key, and its certificate in place of the one
    /// it replaces, so the column family keeps each identity's newest alone. Contextual
    /// validation refuses a version not above the one in force; a checkpointed block is not
    /// checked, so a certificate the rule rejects is skipped here rather than written over a
    /// higher one.
    pub(crate) fn prepare_hot_key_certificate_batch(
        &mut self,
        db: &ZebraDb,
        certificate: &HotKeyCertificate,
        overlay: &mut BondBatchOverlay,
    ) {
        let identity = PubKeyID(certificate.identity());
        let current = overlay.hot_keys.get(&identity).cloned().or_else(|| db.finalizer_hot_key(&identity));
        if !zcash_primitives::bft::hot_key::supersedes(certificate.key_version, current.as_ref().map(|current| current.key_version)) {
            return;
        }
        let published = certificate.published();
        let cf = db.db.cf_handle(FINALIZER_HOT_KEY_BY_ID).unwrap();
        self.zs_insert(&cf, identity, published.clone());
        let cf = db.db.cf_handle(FINALIZER_HOT_KEY_CERTIFICATE_BY_ID_VERSION).unwrap();
        // A batch applies in order, so this deletes a row an earlier certificate in it inserted.
        if let Some(current) = current {
            self.zs_delete(&cf, HotKeyVersion(identity, current.key_version));
        }
        self.zs_insert(&cf, HotKeyVersion(identity, certificate.key_version), certificate.clone());
        overlay.hot_keys.insert(identity, published);
    }

    /// Prepare the aggregated-stakes snapshot for `hash` into this batch: the total
    /// active bond amount per finalizer as of this block, plus each finalizer's own
    /// reward bank (a virtual bond on itself), i.e. the database's bond and bank sets
    /// with this batch's own writes (`overlay`) applied on top.
    pub fn prepare_aggregated_stakes_batch(
        &mut self,
        db: &ZebraDb,
        hash: block::Hash,
        height: Height,
        overlay: &BondBatchOverlay,
    ) {
        let mut active_bonds: Vec<(PubKeyID, u64)> = Vec::new();
        let mut banks: Vec<(PubKeyID, u64)> = Vec::new();

        let mut unseen: HashSet<BondKey> = overlay
            .bonds
            .keys()
            .chain(overlay.statuses.keys())
            .copied()
            .collect();

        for (key, bond, status) in db.all_bonds() {
            unseen.remove(&key);
            let status = overlay.statuses.get(&key).unwrap_or(&status);
            if status.is_active() {
                let bond = overlay.bonds.get(&key).unwrap_or(&bond);
                let amount: u64 = bond.amount.into();
                active_bonds.push((bond.target_finalizer, amount));
            }
        }

        // Keys this batch touches that `all_bonds` didn't yield, in particular bonds
        // created in this block.
        for key in unseen {
            let Some(status) = overlay
                .statuses
                .get(&key)
                .cloned()
                .or_else(|| db.bond_status(&key))
            else {
                continue;
            };
            if !status.is_active() {
                continue;
            }
            let Some(bond) = overlay
                .bonds
                .get(&key)
                .cloned()
                .or_else(|| db.bond(&key))
            else {
                continue;
            };
            let amount: u64 = bond.amount.into();
            active_bonds.push((bond.target_finalizer, amount));
        }

        for (finalizer, bank) in db.all_finalizer_rewards() {
            let bank = overlay.banks.get(&finalizer).copied().unwrap_or(bank);
            banks.push((finalizer, bank));
        }
        for (finalizer, bank) in &overlay.banks {
            // banks first credited in this block have no db row yet
            if !db.finalizer_reward_by_key_cf().zs_contains(finalizer) {
                banks.push((*finalizer, *bank));
            }
        }

        crate::new_network::bft::trace_stake_inputs(hash, height, active_bonds.iter().copied(), banks.iter().copied());
        let aggregated = aggregate_stakes(active_bonds, banks);
        let hot_keys = snapshot_hot_keys(
            &aggregated,
            |finalizer| overlay.hot_keys.get(finalizer).cloned().or_else(|| db.finalizer_hot_key(finalizer)),
            db.network().crosslink_parameters().active_roster_max_n,
        );
        let cf = db.db.cf_handle(AGGREGATED_STAKES_BY_HASH).unwrap();
        self.zs_insert(&cf, hash, AggregatedStakes(aggregated, hot_keys));
    }

    /// Insert a new bond into the database batch.
    ///
    /// Inserts into:
    /// - `bond_by_key`: stores the bond data
    /// - `bond_status_by_key`: stores Active status
    fn prepare_new_bond(
        &mut self,
        db: &DiskDb,
        bond_key: BondKey,
        bond: Bond,
        overlay: &mut BondBatchOverlay,
    ) {
        let bond_by_key_cf = db.cf_handle(BOND_BY_KEY).unwrap();
        let bond_status_by_key_cf = db.cf_handle(BOND_STATUS_BY_KEY).unwrap();

        // Insert bond data
        overlay.bonds.insert(bond_key, bond.clone());
        self.zs_insert(&bond_by_key_cf, bond_key, bond);

        // Insert active status
        overlay.statuses.insert(bond_key, BondStatus::Active);
        self.zs_insert(&bond_status_by_key_cf, bond_key, BondStatus::Active);
    }

    /// Mark a bond as unbonding in the database batch.
    ///
    /// Updates `bond_status_by_key` to Unbonding status.
    ///
    /// # Errors
    ///
    /// Returns an error if the bond doesn't exist or is not active.
    fn prepare_unbonding_bond(
        &mut self,
        disk_db: &DiskDb,
        zebra_db: &ZebraDb,
        bond_key: BondKey,
        transaction_location: TransactionLocation,
        overlay: &mut BondBatchOverlay,
    ) -> Result<(), BoxError> {
        let bond_status_by_key_cf = disk_db.cf_handle(BOND_STATUS_BY_KEY).unwrap();

        // Verify bond exists and is active
        let current_status = zebra_db
            .bond_status(&bond_key)
            .ok_or_else(|| format!("bond {} not found", bond_key))?;

        if !current_status.is_active() {
            return Err(format!("bond {} is not active", bond_key).into());
        }

        // Update status to unbonding
        let status = BondStatus::Unbonding {
            unbonded_at: transaction_location,
        };
        overlay.statuses.insert(bond_key, status.clone());
        self.zs_insert(&bond_status_by_key_cf, bond_key, status);

        Ok(())
    }

    /// Mark a bond as withdrawn in the database batch.
    ///
    /// Updates `bond_status_by_key` to Withdrawn status.
    ///
    /// # Errors
    ///
    /// Returns an error if the bond doesn't exist or is not unbonding.
    fn prepare_withdrawn_bond(
        &mut self,
        disk_db: &DiskDb,
        zebra_db: &ZebraDb,
        bond_key: BondKey,
        transaction_location: TransactionLocation,
        overlay: &mut BondBatchOverlay,
    ) -> Result<(), BoxError> {
        let bond_status_by_key_cf = disk_db.cf_handle(BOND_STATUS_BY_KEY).unwrap();

        // Verify bond exists and is unbonding
        let current_status = zebra_db
            .bond_status(&bond_key)
            .ok_or_else(|| format!("bond {} not found", bond_key))?;

        if !current_status.is_unbonding() {
            return Err(format!("bond {} is not unbonding", bond_key).into());
        }

        // Update status to withdrawn
        let status = BondStatus::Withdrawn {
            withdrawn_at: transaction_location,
        };
        overlay.statuses.insert(bond_key, status.clone());
        self.zs_insert(&bond_status_by_key_cf, bond_key, status);

        Ok(())
    }

    /// Redelegate a bond to a new finalizer in the database batch.
    ///
    /// Updates only the bond's `target_finalizer` field (not `created_at` or `amount`).
    ///
    /// # Errors
    ///
    /// Returns an error if the bond doesn't exist.
    fn prepare_redelegated_bond(
        &mut self,
        disk_db: &DiskDb,
        zebra_db: &ZebraDb,
        bond_key: BondKey,
        new_target: PubKeyID,
        overlay: &mut BondBatchOverlay,
    ) -> Result<(), BoxError> {
        let bond_by_key_cf = disk_db.cf_handle(BOND_BY_KEY).unwrap();

        // Get current bond from bonds modified in this block first, then fall back to DB.
        // This ensures we use the updated bond if it was modified earlier in this block.
        let bond_opt = overlay.bonds.get(&bond_key).cloned()
            .or_else(|| zebra_db.bond(&bond_key));

        let mut bond = bond_opt.ok_or_else(|| format!("bond {} not found for redelegate", bond_key))?;

        // Update only target_finalizer (not created_at or amount)
        bond.target_finalizer = new_target;

        // Always update the overlay so subsequent operations in this block
        // (e.g., rewards application) see the updated bond instead of the stale DB value
        overlay.bonds.insert(bond_key, bond.clone());

        // Write updated bond
        self.zs_insert(&bond_by_key_cf, bond_key, bond);

        Ok(())
    }
}

#[cfg(test)]
mod finalizer_address_tests {
    use zcash_primitives::{
        bft::{identity::grind_intent_secret, BondKey, BondSalt, BondSignature, FinalizerAddress, PubKeyID},
        transaction::StakingAction,
    };
    use zebra_chain::parameters::Network;

    use crate::{
        service::finalized_state::{DiskWriteBatch, FinalizedState, FromDisk, IntoDisk},
        Config,
    };

    fn chain_id() -> [u8; 32] {
        Network::Mainnet.genesis_hash().0
    }

    /// An address whose stamp passes on mainnet, the test database's chain.
    fn address(secret: u8) -> FinalizerAddress {
        let (_, intent_secret) = grind_intent_secret(&[secret; 32], &chain_id(), &[secret; 32]);
        FinalizerAddress { cold_key_hash: [secret; 32], intent_secret }
    }

    fn identity(address: FinalizerAddress) -> PubKeyID {
        address.checked_identity(&chain_id()).expect("the stamp passes")
    }

    /// Another `r` for the same `K`, whose stamp fails.
    fn forged(address: FinalizerAddress) -> FinalizerAddress {
        let mut forged = address;
        forged.intent_secret[0] ^= 1;
        assert!(!forged.stamp_passes(&chain_id()));
        forged
    }

    fn create(target_finalizer: FinalizerAddress) -> StakingAction {
        StakingAction::Create {
            amount_zats: 1000,
            unique_pubkey: BondKey([1; 32]),
            bond_salt: BondSalt([2; 32]),
            target_finalizer,
            signature: BondSignature::NIL,
        }
    }

    fn redelegate(from_finalizer: FinalizerAddress, to_finalizer: FinalizerAddress) -> StakingAction {
        StakingAction::Redelegate {
            unique_pubkey: BondKey([1; 32]),
            signature: BondSignature::NIL,
            from_finalizer,
            to_finalizer,
            spends: zcash_primitives::transaction::TxId::from_bytes([9; 32]),
        }
    }

    fn finalized_state() -> FinalizedState {
        FinalizedState::new(
            &Config::ephemeral(),
            &Network::Mainnet,
        )
        .expect("opening an ephemeral database should succeed")
    }

    /// A snapshot keeps the keys of the first twice the roster cap of finalizers with a usable
    /// key, in roster order, and the version alone of every other keyed one; a roster built from
    /// it, with any terminated set that leaves out at most the cap of those, is the one the full
    /// keys give.
    #[test]
    fn a_snapshot_keeps_the_keys_of_twice_the_roster() {
        use std::collections::HashSet;
        use zcash_primitives::bft::{hot_key::{PublishedHotKey, NODE_HOT_KEY_SCHEME}, scheme::{PublicKey, SecretKey}};
        use zcash_primitives::transaction::RosterMember;
        use super::snapshot_hot_keys;
        let hot = |k: u8| PublishedHotKey { key_version: u64::from(k), hot_key: SecretKey::derive(NODE_HOT_KEY_SCHEME, &[k; 32], 0).unwrap().public_key() };
        // Stakes 50 down to 10 for identities 1 to 5; 6 ties 4's stake with a higher identity; 7
        // has the most stake and no key, and 8 the next most and a key no roster takes.
        let stakes: Vec<(PubKeyID, u64)> = [(1, 50), (2, 40), (3, 30), (4, 20), (5, 10), (6, 20), (7, 90), (8, 80)]
            .into_iter()
            .map(|(k, stake)| (PubKeyID([k; 32]), stake))
            .collect();
        let hot_key_of = |finalizer: &PubKeyID| match finalizer.0[0] {
            7 => None,
            8 => Some(PublishedHotKey { key_version: 8, hot_key: PublicKey::Ed25519([8; 32]) }),
            k => Some(hot(k)),
        };
        let rows = snapshot_hot_keys(&stakes, hot_key_of, 2);
        let kept: Vec<u8> = rows.iter().filter(|(_, hot_key)| hot_key.kept().is_some()).map(|(finalizer, _)| finalizer.0[0]).collect();
        assert_eq!(kept, [1, 2, 3, 6], "the four with the most stake and a usable key, 6 above 4 on the tie");
        assert_eq!(rows.len(), 7, "every keyed finalizer has a row, the keyless none");
        for (finalizer, hot_key) in &rows {
            assert_eq!(hot_key.key_version(), u64::from(finalizer.0[0]));
            if let Some(published) = hot_key.kept() {
                assert_eq!(*published, hot(finalizer.0[0]));
            }
        }
        assert!(rows.windows(2).all(|pair| pair[0].0 < pair[1].0), "in finalizer order");

        // Built from the rows, the roster is the one the full keys give, cut to the cap, while
        // the terminated leave out at most the cap of the four kept.
        let members = |hot_key: &dyn Fn(&PubKeyID) -> Option<PublishedHotKey>| -> Vec<RosterMember> {
            stakes.iter().map(|&(pub_key, voting_power)| RosterMember { pub_key, voting_power, hot_key: hot_key(&pub_key), ..Default::default() }).collect()
        };
        let seats = |hot_key: &dyn Fn(&PubKeyID) -> Option<PublishedHotKey>, terminated: &[u8]| -> Vec<_> {
            let terminated: HashSet<PubKeyID> = terminated.iter().map(|&k| PubKeyID([k; 32])).collect();
            crate::new_network::bft::tenderlink_roster_for(&members(hot_key), &terminated)
                .into_iter()
                .take(2)
                .map(|m| (m.pub_key.0[0], m.stake, m.cumulative_stake, m.key_version, m.hot_key))
                .collect()
        };
        let from_rows = |finalizer: &PubKeyID| rows.iter().find(|(held, _)| held == finalizer).and_then(|(_, hot_key)| hot_key.kept().cloned());
        for (terminated, roster) in [(&[][..], [1u8, 2]), (&[2, 7][..], [1, 3]), (&[1, 2][..], [3, 6]), (&[2, 3][..], [1, 6])] {
            let from_keys = seats(&hot_key_of, terminated);
            assert_eq!(from_keys.iter().map(|seat| seat.0).collect::<Vec<u8>>(), roster, "terminated {terminated:?}");
            assert_eq!(seats(&from_rows, terminated), from_keys, "terminated {terminated:?}");
        }
        // Three of the four kept terminated, more than the cap: 4's key is not kept, and the
        // roster built from the rows is short of it.
        assert_eq!(seats(&hot_key_of, &[1, 2, 3]).iter().map(|seat| seat.0).collect::<Vec<u8>>(), [6, 4]);
        assert_eq!(seats(&from_rows, &[1, 2, 3]).iter().map(|seat| seat.0).collect::<Vec<u8>>(), [6]);
    }

    /// The finalized state keeps each identity's newest certificate alone: one replacing it in a
    /// later batch, or two in one batch, leave only the newest, and a stale one changes nothing.
    #[test]
    fn only_the_newest_hot_key_certificate_is_kept() {
        use zcash_primitives::bft::{
            hot_key::{HotKeyCertificate, NODE_HOT_KEY_SCHEME},
            scheme::{ColdPublicKey, ColdSignature, SecretKey, BLINCS_PUBLIC_KEY_BYTES, BLINCS_SIGNATURE_BYTES},
        };
        use super::BondBatchOverlay;
        // The store reads no signature, so the cold key and its signature are stand-ins.
        let certificate = |key_version: u64| HotKeyCertificate {
            chain_id: chain_id(),
            key_version,
            hot_key: SecretKey::derive(NODE_HOT_KEY_SCHEME, &[9; 32], 0).unwrap().public_key(),
            cold_key: ColdPublicKey::Blincs([1; BLINCS_PUBLIC_KEY_BYTES]),
            intent_commitment: [2; 32],
            cold_signature: ColdSignature::Blincs(Box::new([3; BLINCS_SIGNATURE_BYTES])),
        };
        let identity = PubKeyID(certificate(0).identity());
        let state = finalized_state();
        let db = &state.db;
        let write = |versions: &[u64]| {
            let mut batch = DiskWriteBatch::new();
            let mut overlay = BondBatchOverlay::default();
            for &version in versions {
                batch.prepare_hot_key_certificate_batch(db, &certificate(version), &mut overlay);
            }
            db.write_batch(batch).unwrap();
        };
        let kept = || (0..6).filter(|&version| db.finalizer_hot_key_certificate(identity, version).is_some()).collect::<Vec<u64>>();

        write(&[1]);
        assert_eq!(kept(), [1]);
        write(&[3]);
        assert_eq!(kept(), [3], "a later batch replaces it");
        write(&[4, 5]);
        assert_eq!(kept(), [5], "two in one batch leave the newer");
        assert_eq!(db.finalizer_hot_key(&identity).map(|published| published.key_version), Some(5));
        write(&[2]);
        assert_eq!(kept(), [5], "a stale one changes nothing");
        assert_eq!(db.finalizer_hot_key_certificate(identity, 5), Some(certificate(5)));
    }

    #[test]
    fn finalizer_address_round_trips_through_disk_format() {
        let a = FinalizerAddress { cold_key_hash: [4; 32], intent_secret: [5; 16] };
        let bytes = a.as_bytes();
        assert_eq!(&bytes[..32], &a.cold_key_hash);
        assert_eq!(&bytes[32..], &a.intent_secret);
        assert_eq!(<FinalizerAddress as FromDisk>::from_bytes(bytes), a);
    }

    #[test]
    fn committed_create_and_redelegate_addresses_are_indexed_once_their_stamp_passes() {
        let state = finalized_state();
        let db = &state.db;
        let (a, b, c) = (address(1), address(2), address(3));

        // An address whose stamp fails, ahead of the real one, must not claim the identity or
        // block it.
        let mut batch = DiskWriteBatch::new();
        batch.prepare_finalizer_addresses_batch(
            db,
            &[create(forged(a)), create(a), redelegate(b, forged(c))],
        );
        db.write_batch(batch).unwrap();

        assert_eq!(db.finalizer_address(&identity(a)), Some(a));
        assert_eq!(db.finalizer_address(&identity(b)), Some(b));
        assert_eq!(db.finalizer_address(&identity(c)), None);
        assert_eq!(db.finalizer_address(&forged(a).identity(&chain_id())), None);

        // A later block reveals `c` as a redelegate destination; the stored `a` is never replaced.
        let mut batch = DiskWriteBatch::new();
        batch.prepare_finalizer_addresses_batch(db, &[redelegate(forged(a), c)]);
        db.write_batch(batch).unwrap();

        assert_eq!(db.finalizer_address(&identity(a)), Some(a));
        assert_eq!(db.finalizer_address(&identity(c)), Some(c));
        assert_eq!(db.all_finalizer_addresses().len(), 3);
    }

    #[test]
    fn staking_actions_without_addresses_index_nothing() {
        let state = finalized_state();
        let db = &state.db;

        let mut batch = DiskWriteBatch::new();
        batch.prepare_finalizer_addresses_batch(
            db,
            &[
                StakingAction::Unbond { unique_pubkey: BondKey([1; 32]), signature: BondSignature::NIL, spends: zcash_primitives::transaction::TxId::from_bytes([9; 32]) },
                StakingAction::ConvertFinalizerReward {
                    this_finalizer: PubKeyID([5; 32]),
                    amount_zats: 1,
                    last_conversion: zcash_primitives::transaction::TxId::NULL,
                    unique_pubkey: BondKey([3; 32]),
                    bond_salt: BondSalt([4; 32]),
                    finalizer_signature: zcash_primitives::bft::scheme::TaggedSignature::ed25519([0; 64]),
                    signature: BondSignature::NIL,
                },
            ],
        );
        db.write_batch(batch).unwrap();

        // An identity (ConvertFinalizerReward's `this_finalizer`) is never turned into an address.
        assert!(db.all_finalizer_addresses().is_empty());
    }
}
