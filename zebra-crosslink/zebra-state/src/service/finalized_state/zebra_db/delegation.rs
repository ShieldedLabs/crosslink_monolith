//! Delegation bond database access and write methods.

use std::collections::{HashMap, HashSet};

use zcash_primitives::{bft::{hot_key::{HotKeyCertificate, PublishedHotKey}, FinalizerAddress, PubKeyID}, transaction::StakingAction};
use zebra_chain::{amount::{Amount, NonNegative}, block, block::Height};

use crate::{
    request::FinalizedBlock,
    service::finalized_state::{
        disk_db::{DiskDb, DiskWriteBatch, ReadDisk, WriteDisk},
        disk_format::{AggregatedStakes, RawBytes, BondKey, BondStatus, DelegationBond, HotKeyVersion, TransactionLocation},
        zebra_db::ZebraDb,
        TypedColumnFamily,
    },
    BoxError,
};

/// The name of the delegation bond by key column family.
pub const DELEGATION_BOND_BY_KEY: &str = "delegation_bond_by_key";

/// The name of the bond status by key column family.
pub const BOND_STATUS_BY_KEY: &str = "bond_status_by_key";

/// The name of the aggregated stakes by hash column family.
pub const AGGREGATED_STAKES_BY_HASH: &str = "aggregated_stakes_by_hash";

/// The name of the finalizer reward bank column family: finalizer key -> unconverted
/// commission. Only keys that have ever earned commission have a row.
pub const FINALIZER_REWARD_BY_KEY: &str = "finalizer_reward_by_key";

/// The type for reading delegation bonds from the database.
pub type DelegationBondByKeyCf<'cf> = TypedColumnFamily<'cf, BondKey, DelegationBond>;

/// The type for reading bond status from the database.
pub type BondStatusByKeyCf<'cf> = TypedColumnFamily<'cf, BondKey, BondStatus>;

/// The type for reading aggregated stakes from the database.
pub type AggregatedStakesByHashCf<'cf> = TypedColumnFamily<'cf, block::Hash, AggregatedStakes>;

/// The type for reading finalizer reward banks from the database.
pub type FinalizerRewardByKeyCf<'cf> = TypedColumnFamily<'cf, PubKeyID, Amount<NonNegative>>;

/// The name of the finalizer address column family: identity -> the first [`FinalizerAddress`]
/// a committed staking action named it by.
///
/// An identity cannot be turned into an address: the address carries the intent secret `r`, which
/// the identity commits to by hash and only the cold seed gives. So the only honest source of an
/// address is one the chain already carried, in a `CreateNewDelegationBond` target or either end
/// of a `RetargetDelegationBond`. An address whose stamp passes names exactly one identity on the
/// chain, so the first one seen is kept and rows are never rewritten or deleted.
pub const FINALIZER_ADDRESS_BY_KEY: &str = "finalizer_address_by_key";

/// The name of the finalizer hot key column family: identity -> the hot key and version its
/// newest published certificate names. Only identities that have published one have a row; a
/// row is replaced only by a higher version, and never deleted.
pub const FINALIZER_HOT_KEY_BY_ID: &str = "finalizer_hot_key_by_id";

/// The type for reading finalizer hot keys from the database.
pub type FinalizerHotKeyByIdCf<'cf> = TypedColumnFamily<'cf, PubKeyID, PublishedHotKey>;

/// The name of the hot-key certificate column family: (identity, version) -> the certificate that
/// published that version, for each that came into force in a finalized block. Never rewritten or
/// deleted. Nothing in consensus reads it: it is kept for evidence an operator exports.
pub const FINALIZER_HOT_KEY_CERTIFICATE_BY_ID_VERSION: &str = "finalizer_hot_key_certificate_by_id_version";

/// The type for reading hot-key certificates from the database.
pub type FinalizerHotKeyCertificateByIdVersionCf<'cf> = TypedColumnFamily<'cf, HotKeyVersion, HotKeyCertificate>;

/// The type for reading finalizer addresses from the database.
pub type FinalizerAddressByKeyCf<'cf> = TypedColumnFamily<'cf, PubKeyID, FinalizerAddress>;

/// The finalizer addresses a staking action carries: Create's target, and Retarget's
/// destination and source. Consensus checks each one's stamp, but they are unchecked data here;
/// callers check before trusting one.
pub(crate) fn staking_action_finalizer_addresses(
    action: &StakingAction,
) -> [Option<FinalizerAddress>; 2] {
    [action.target_finalizer_address(), action.from_finalizer_address()]
}

impl ZebraDb {
    // Column family convenience methods

    /// Returns a typed handle to the delegation bond by key column family.
    pub(crate) fn delegation_bond_by_key_cf(&self) -> DelegationBondByKeyCf<'_> {
        DelegationBondByKeyCf::new(&self.db, DELEGATION_BOND_BY_KEY)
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

    /// The finalized certificate that put `identity`'s hot key of `key_version` in force, if any.
    pub fn finalizer_hot_key_certificate(&self, identity: PubKeyID, key_version: u64) -> Option<HotKeyCertificate> {
        FinalizerHotKeyCertificateByIdVersionCf::new(&self.db, FINALIZER_HOT_KEY_CERTIFICATE_BY_ID_VERSION)
            .expect("column family was created when database was created")
            .zs_get(&HotKeyVersion(identity, key_version))
    }

    /// Every published hot key, used to seed a non-finalized chain.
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

    /// The length of the first indexed finalizer address, read without decoding it, so that
    /// opening a cache from an older format refuses with an error instead of panicking at the
    /// first read of the index. `None` when nothing is indexed.
    pub(crate) fn first_finalizer_address_disk_len(&self) -> Option<usize> {
        let cf = self
            .db
            .cf_handle(FINALIZER_ADDRESS_BY_KEY)
            .expect("column family was created when database was created");
        self.db
            .zs_first_key_value::<_, RawBytes, RawBytes>(&cf)
            .map(|(_, address)| address.raw_bytes().len())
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

    // Read delegation bond methods

    /// Returns the [`DelegationBond`] for a bond key, if it is in the finalized state.
    pub fn delegation_bond(&self, bond_key: &BondKey) -> Option<DelegationBond> {
        self.delegation_bond_by_key_cf().zs_get(bond_key)
    }

    /// Returns the [`BondStatus`] for a bond key, if it is in the finalized state.
    pub fn bond_status(&self, bond_key: &BondKey) -> Option<BondStatus> {
        self.bond_status_by_key_cf().zs_get(bond_key)
    }

    /// Returns the [`DelegationBond`] and [`BondStatus`] for a bond key,
    /// if it is in the finalized state.
    pub fn delegation_bond_with_status(
        &self,
        bond_key: &BondKey,
    ) -> Option<(DelegationBond, BondStatus)> {
        let bond = self.delegation_bond(bond_key)?;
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
    pub fn active_bonds(&self) -> impl Iterator<Item = (BondKey, DelegationBond)> + '_ {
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
    /// Used to initialize the non-finalized chain's delegation_bonds HashMap.
    pub fn all_bonds(&self) -> impl Iterator<Item = (BondKey, DelegationBond, BondStatus)> + '_ {
        let bond_status_cf = self.bond_status_by_key_cf();
        let delegation_bond_cf = self.delegation_bond_by_key_cf();

        bond_status_cf
            .zs_items_in_range_ordered(..)
            .into_iter()
            .filter_map(move |(key, status)| {
                let bond = delegation_bond_cf.zs_get(&key)?;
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
pub(crate) fn snapshot_hot_keys(
    stakes: &[(PubKeyID, u64)],
    hot_key_of: impl Fn(&PubKeyID) -> Option<PublishedHotKey>,
) -> Vec<(PubKeyID, PublishedHotKey)> {
    let mut hot_keys: Vec<(PubKeyID, PublishedHotKey)> = stakes
        .iter()
        .filter_map(|(finalizer, _)| Some((*finalizer, hot_key_of(finalizer)?)))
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
    bonds: HashMap<BondKey, DelegationBond>,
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
    pub fn prepare_finalizer_addresses_batch<'a>(
        &mut self,
        db: &ZebraDb,
        actions: impl IntoIterator<Item = &'a StakingAction>,
    ) {
        let finalizer_address_by_key_cf = db.db.cf_handle(FINALIZER_ADDRESS_BY_KEY).unwrap();
        let mut indexed: HashSet<PubKeyID> = HashSet::new();
        let chain_id = db.network().genesis_hash().0;

        for address in actions
            .into_iter()
            .flat_map(staking_action_finalizer_addresses)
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

    /// Prepare the delegation bond writes for `finalized.block` into this batch, and
    /// return the overlay of those writes for the stakes snapshot.
    ///
    /// # Errors
    ///
    /// - Returns an error if any delegation bond operation is invalid.
    pub fn prepare_delegation_bonds_batch(
        &mut self,
        db: &ZebraDb,
        finalized: &FinalizedBlock,
        height: &Height,
    ) -> Result<BondBatchOverlay, BoxError> {
        // Process transactions to update bond state
        use zcash_primitives::transaction::StakingActionKind;

        // Also serves the in-block role of `bonds_created_in_block`: rewards and
        // retargets must see bonds created or modified earlier in this same block,
        // which aren't in the DB yet.
        let mut overlay = BondBatchOverlay::default();
        // Finalizer banks this block changes (Convert debits, commission credits),
        // read once from the db and written once at the end.
        // A slash empties its finalizers' banks before the block's staking actions and
        // commissions, as the non-finalized state does, so they start from zero. The value
        // stays in the finalizer rewards pool.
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
                    StakingActionKind::CreateNewDelegationBond => {
                        // Extract bond data
                        let amount = Amount::try_from(staking_action.amount_zats())?;
                        let target_finalizer = staking_action.target_finalizer(&chain_id);

                        let bond =
                            DelegationBond::new(amount, target_finalizer, transaction_location);

                        // Insert new bond
                        self.prepare_new_delegation_bond(&db.db, bond_key, bond, &mut overlay);
                    }
                    StakingActionKind::BeginDelegationUnbonding => {
                        // Mark bond as unbonding
                        self.prepare_unbonding_delegation_bond(&db.db, db, bond_key, transaction_location, &mut overlay)?;
                    }
                    StakingActionKind::WithdrawDelegationBond => {
                        // Mark bond as withdrawn
                        self.prepare_withdrawn_delegation_bond(&db.db, db, bond_key, transaction_location, &mut overlay)?;
                    }
                    StakingActionKind::RetargetDelegationBond => {
                        // Update the bond's target_finalizer
                        let new_target = staking_action.target_finalizer(&chain_id);
                        self.prepare_retarget_delegation_bond(
                            &db.db,
                            db,
                            bond_key,
                            new_target,
                            &mut overlay,
                        )?;
                    }
                    StakingActionKind::ConvertFinalizerRewardToDelegationBond => {
                        let finalizer = staking_action.target_finalizer(&chain_id);
                        let amount_zats = staking_action.amount_zats();
                        let bank = banks.entry(finalizer).or_insert_with(|| db.finalizer_reward(&finalizer));
                        *bank = bank.checked_sub(amount_zats).ok_or_else(|| {
                            format!("finalizer {} bank cannot cover conversion of {amount_zats}", finalizer)
                        })?;

                        let bond = DelegationBond::new(Amount::try_from(amount_zats)?, finalizer, transaction_location);
                        self.prepare_new_delegation_bond(&db.db, bond_key, bond, &mut overlay);
                    }
                    StakingActionKind::PublishHotKey => {
                        // Contextual validation refuses a version not above the one in force;
                        // a checkpointed block is not checked, so one the rule rejects is skipped
                        // here rather than written over a higher one.
                        let certificate = staking_action.hot_key_certificate().expect("the kind is PublishHotKey");
                        let identity = PubKeyID(certificate.identity());
                        let current = overlay.hot_keys.get(&identity).cloned().or_else(|| db.finalizer_hot_key(&identity));
                        if zcash_primitives::bft::hot_key::supersedes(certificate.key_version, current.map(|current| current.key_version)) {
                            let published = certificate.published();
                            let cf = db.db.cf_handle(FINALIZER_HOT_KEY_BY_ID).unwrap();
                            self.zs_insert(&cf, identity, published.clone());
                            let cf = db.db.cf_handle(FINALIZER_HOT_KEY_CERTIFICATE_BY_ID_VERSION).unwrap();
                            self.zs_insert(&cf, HotKeyVersion(identity, certificate.key_version), certificate.clone());
                            overlay.hot_keys.insert(identity, published);
                        }
                    }
                    StakingActionKind::Null => {}
                }

                if staking_action.spends().is_some() {
                    let mut bond = overlay.bonds.get(&bond_key).cloned()
                        .or_else(|| db.delegation_bond(&bond_key))
                        .ok_or_else(|| format!("bond {} not found for a spent bond txid", bond_key))?;
                    bond.bond_txid = Some(zcash_primitives::transaction::TxId::from(transaction.hash()));
                    overlay.bonds.insert(bond_key, bond);
                    let delegation_bond_by_key_cf = db.db.cf_handle(DELEGATION_BOND_BY_KEY).unwrap();
                    self.zs_insert(&delegation_bond_by_key_cf, bond_key, bond);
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
        let delegation_bond_by_key_cf = db.db.cf_handle(DELEGATION_BOND_BY_KEY).unwrap();
        for (bond_key, reward_amount) in &finalized.bond_rewards {
            // Get current bond from bonds modified in this block first, then fall back to DB.
            // This ensures we use the updated bond if it was retargeted/created in this block.
            let bond_opt = overlay.bonds.get(bond_key).cloned()
                .or_else(|| db.delegation_bond(bond_key));

            if let Some(mut bond) = bond_opt {
                // Add reward to bond amount
                bond.amount = (bond.amount + Amount::try_from(*reward_amount as i64)?)?;
                // Write updated bond back
                overlay.bonds.insert(*bond_key, bond.clone());
                self.zs_insert(&delegation_bond_by_key_cf, *bond_key, bond);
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

    /// Prepare the aggregated-stakes snapshot for `hash` into this batch: the total
    /// active bond amount per finalizer as of this block, plus each finalizer's own
    /// reward bank (a virtual bond on itself), i.e. the database's bond and bank sets
    /// with this batch's own writes (`overlay`) applied on top.
    pub fn prepare_aggregated_stakes_batch(
        &mut self,
        db: &ZebraDb,
        hash: block::Hash,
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
                .or_else(|| db.delegation_bond(&key))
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

        let aggregated = aggregate_stakes(active_bonds, banks);
        let hot_keys = snapshot_hot_keys(&aggregated, |finalizer| {
            overlay.hot_keys.get(finalizer).cloned().or_else(|| db.finalizer_hot_key(finalizer))
        });
        let cf = db.db.cf_handle(AGGREGATED_STAKES_BY_HASH).unwrap();
        self.zs_insert(&cf, hash, AggregatedStakes(aggregated, hot_keys));
    }

    /// Insert a new delegation bond into the database batch.
    ///
    /// Inserts into:
    /// - `delegation_bond_by_key`: stores the bond data
    /// - `bond_status_by_key`: stores Active status
    fn prepare_new_delegation_bond(
        &mut self,
        db: &DiskDb,
        bond_key: BondKey,
        bond: DelegationBond,
        overlay: &mut BondBatchOverlay,
    ) {
        let delegation_bond_by_key_cf = db.cf_handle(DELEGATION_BOND_BY_KEY).unwrap();
        let bond_status_by_key_cf = db.cf_handle(BOND_STATUS_BY_KEY).unwrap();

        // Insert bond data
        overlay.bonds.insert(bond_key, bond.clone());
        self.zs_insert(&delegation_bond_by_key_cf, bond_key, bond);

        // Insert active status
        overlay.statuses.insert(bond_key, BondStatus::Active);
        self.zs_insert(&bond_status_by_key_cf, bond_key, BondStatus::Active);
    }

    /// Mark a delegation bond as unbonding in the database batch.
    ///
    /// Updates `bond_status_by_key` to Unbonding status.
    ///
    /// # Errors
    ///
    /// Returns an error if the bond doesn't exist or is not active.
    fn prepare_unbonding_delegation_bond(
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

    /// Mark a delegation bond as withdrawn in the database batch.
    ///
    /// Updates `bond_status_by_key` to Withdrawn status.
    ///
    /// # Errors
    ///
    /// Returns an error if the bond doesn't exist or is not unbonding.
    fn prepare_withdrawn_delegation_bond(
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

    /// Retarget a delegation bond to a new finalizer in the database batch.
    ///
    /// Updates only the bond's `target_finalizer` field (not `created_at` or `amount`).
    ///
    /// # Errors
    ///
    /// Returns an error if the bond doesn't exist.
    fn prepare_retarget_delegation_bond(
        &mut self,
        disk_db: &DiskDb,
        zebra_db: &ZebraDb,
        bond_key: BondKey,
        new_target: PubKeyID,
        overlay: &mut BondBatchOverlay,
    ) -> Result<(), BoxError> {
        let delegation_bond_by_key_cf = disk_db.cf_handle(DELEGATION_BOND_BY_KEY).unwrap();

        // Get current bond from bonds modified in this block first, then fall back to DB.
        // This ensures we use the updated bond if it was modified earlier in this block.
        let bond_opt = overlay.bonds.get(&bond_key).cloned()
            .or_else(|| zebra_db.delegation_bond(&bond_key));

        let mut bond = bond_opt.ok_or_else(|| format!("bond {} not found for retarget", bond_key))?;

        // Update only target_finalizer (not created_at or amount)
        bond.target_finalizer = new_target;

        // Always update the overlay so subsequent operations in this block
        // (e.g., rewards application) see the updated bond instead of the stale DB value
        overlay.bonds.insert(bond_key, bond.clone());

        // Write updated bond
        self.zs_insert(&delegation_bond_by_key_cf, bond_key, bond);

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
        StakingAction::CreateNewDelegationBond {
            amount_zats: 1000,
            unique_pubkey: BondKey([1; 32]),
            bond_salt: BondSalt([2; 32]),
            target_finalizer,
            signature: BondSignature::NIL,
        }
    }

    fn retarget(from_finalizer: FinalizerAddress, to_finalizer: FinalizerAddress) -> StakingAction {
        StakingAction::RetargetDelegationBond {
            unique_pubkey: BondKey([1; 32]),
            signature: BondSignature::NIL,
            from_finalizer,
            to_finalizer,
            spends: None,
        }
    }

    fn finalized_state() -> FinalizedState {
        FinalizedState::new(
            &Config::ephemeral(),
            &Network::Mainnet,
            #[cfg(feature = "elasticsearch")]
            false,
        )
        .expect("opening an ephemeral database should succeed")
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
    fn committed_create_and_retarget_addresses_are_indexed_once_their_stamp_passes() {
        let state = finalized_state();
        let db = &state.db;
        let (a, b, c) = (address(1), address(2), address(3));

        // An address whose stamp fails, ahead of the real one, must not claim the identity or
        // block it.
        let mut batch = DiskWriteBatch::new();
        batch.prepare_finalizer_addresses_batch(
            db,
            &[create(forged(a)), create(a), retarget(b, forged(c))],
        );
        db.write_batch(batch).unwrap();

        assert_eq!(db.finalizer_address(&identity(a)), Some(a));
        assert_eq!(db.finalizer_address(&identity(b)), Some(b));
        assert_eq!(db.finalizer_address(&identity(c)), None);
        assert_eq!(db.finalizer_address(&forged(a).identity(&chain_id())), None);

        // A later block reveals `c` as a retarget destination; the stored `a` is never replaced.
        let mut batch = DiskWriteBatch::new();
        batch.prepare_finalizer_addresses_batch(db, &[retarget(forged(a), c)]);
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
                StakingAction::BeginDelegationUnbonding { unique_pubkey: BondKey([1; 32]), signature: BondSignature::NIL, spends: None },
                StakingAction::ConvertFinalizerRewardToDelegationBond {
                    this_finalizer: PubKeyID([5; 32]),
                    amount_zats: 1,
                    unique_pubkey: BondKey([3; 32]),
                    bond_salt: BondSalt([4; 32]),
                    finalizer_signature: zcash_primitives::bft::scheme::TaggedSignature::ed25519([0; 64]),
                    signature: BondSignature::NIL,
                },
            ],
        );
        db.write_batch(batch).unwrap();

        // An identity (Convert's `this_finalizer`) is never turned into an address.
        assert!(db.all_finalizer_addresses().is_empty());
    }

    /// A cache whose index holds zfinv1's longer addresses is refused at open with an error
    /// naming the cause, instead of panicking at the index's first read.
    #[test]
    fn opening_a_cache_with_older_finalizer_addresses_is_refused() {
        use crate::{service::finalized_state::{disk_db::WriteDisk, disk_format::RawBytes}, StateInitError};

        let _init_guard = zebra_test::init();
        let cache_dir = tempfile::tempdir().expect("a temporary cache directory");
        let config = Config { cache_dir: cache_dir.path().to_path_buf(), ephemeral: false, ..Config::default() };
        let open = || FinalizedState::new(&config, &Network::Mainnet, #[cfg(feature = "elasticsearch")] false);

        // Written as an older build left it: this build's format checks, which read the index,
        // never ran over it.
        {
            let state = FinalizedState::new_with_debug(&config, &Network::Mainnet, true, #[cfg(feature = "elasticsearch")] false, false)
                .expect("a new cache opens");
            let db = &state.db;
            let cf = db.db.cf_handle(super::FINALIZER_ADDRESS_BY_KEY).unwrap();
            let mut batch = DiskWriteBatch::new();
            batch.zs_insert(&cf, RawBytes::new_raw_bytes(vec![1; 32]), RawBytes::new_raw_bytes(vec![2; 96]));
            db.write_batch(batch).unwrap();
        }

        match open() {
            Err(StateInitError::OlderFinalizerAddressFormat { len: 96, expected: 48, .. }) => {}
            Err(other) => panic!("expected OlderFinalizerAddressFormat, got: {other:?}"),
            Ok(_) => panic!("a cache of 96-byte addresses opened"),
        }
    }
}
