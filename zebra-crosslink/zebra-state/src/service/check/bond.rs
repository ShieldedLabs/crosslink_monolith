//! Bond validation for contextual checks.

use std::collections::HashMap;

use zcash_primitives::bft::{BondKey, PubKeyID};
use zcash_primitives::transaction::TxId;

use crate::{
    service::{
        finalized_state::{disk_format::{Bond, TransactionLocation}, ZebraDb},
        non_finalized_state::{BondStatusInChain, Chain},
    },
    SemanticallyVerifiedBlock, ValidateContextError,
};

/// Validate all bond operations in a [`SemanticallyVerifiedBlock`].
/// If any of the operations are invalid, return an error.
///
/// This function:
/// - Validates that Create doesn't name a live bond's key
/// - Validates that Unbond references existing active bonds created at least
///   the network's staking action delay earlier
/// - Validates that Withdraw references existing unbonding bonds unbonded at least
///   the network's staking action delay earlier, on a chain that has finalized far enough past
///   the unbonding
/// - Validates that Redelegate references existing active bonds
pub fn validate_bonds(
    semantically_verified: &SemanticallyVerifiedBlock,
    non_finalized_chain: &Chain,
    finalized_state: &ZebraDb,
) -> Result<(), ValidateContextError> {
    let mut in_block = InBlockBonds::default();
    for (index, (transaction, transaction_hash)) in semantically_verified.block.transactions.iter().zip(semantically_verified.transaction_hashes.iter()).enumerate() {
        if let Some(staking_action) = transaction.staking_action() {
            if let zcash_primitives::transaction::StakingAction::ConvertFinalizerReward {
                unique_pubkey, this_finalizer, amount_zats, last_conversion, finalizer_signature, ..
            } = &staking_action {
                network_trace::staking::record(|| {
                    let expected = in_block.last_conversions.get(this_finalizer).copied()
                        .unwrap_or_else(|| last_reward_conversion(this_finalizer, Some(non_finalized_chain), finalized_state));
                    let published = in_block.published_hot_key(this_finalizer, non_finalized_chain, finalized_state);
                    let signed = published.as_ref().is_some_and(|key|
                        zcash_primitives::bft::verify_finalizer_reward_conversion(
                            &key.hot_key, &non_finalized_chain.network().genesis_hash().0, *this_finalizer,
                            unique_pubkey, *amount_zats, *last_conversion,
                            finalizer_signature));
                    format!("Conversion {} {} {last_conversion} {expected} {signed}",
                        semantically_verified.hash, TxId::from(*transaction_hash))
                });
            }
            let result = in_block.apply(&staking_action, *transaction_hash, semantically_verified.height, non_finalized_chain, finalized_state);
            network_trace::staking::record(|| {
                let block = semantically_verified;
                let header = &block.block.header;
                let tx = TxId::from(*transaction_hash);
                let a = &staking_action;
                // A hot-key certificate is traced by the identity it names.
                let key = match (a.bond_key(), a.hot_key_identity()) {
                    (Some(bond_key), _) => blake3::hash(bond_key.as_bytes()),
                    (None, identity) => blake3::hash(&identity.unwrap_or_default().0),
                };
                let chain_id = non_finalized_chain.network().genesis_hash().0;
                let from = a.from_finalizer_address().map_or_else(|| "-".into(), |x| blake3::hash(&x.identity(&chain_id).0).to_string());
                let target = blake3::hash(&a.target_finalizer(&chain_id).0);
                let spends = a.spends().map_or_else(|| "-".into(), |id| id.to_string());
                // Distinguish a null citation from a check that was never made. A
                // second withdrawal in this block can reuse the first calculation.
                let candidate = match in_block.chain_finalized_height.get() {
                    None => "unread".to_owned(),
                    Some(None) => "-".to_owned(),
                    Some(Some(height)) => height.0.to_string(),
                };
                format!("Action {} {} {} {index} {tx} {:?} {key} {from} {target} {} {spends} {candidate} {}",
                        block.hash, header.previous_block_hash, block.height.0, a.kind(), a.amount_zats(), result.is_ok())
            });
            result?;
        }
    }

    Ok(())
}

/// Applies `staking_actions` in order, as the block at `height` on `non_finalized_chain` would,
/// and returns the indices of the ones that block would be rejected for. A rejected action is
/// left out, so the ones after it are checked as if it were not there.
///
/// This is how a block template keeps only actions its block will accept: the rules are the
/// ones [`validate_bonds`] applies, not a second copy that can drift from them.
pub fn invalid_staking_actions(
    staking_actions: &[(zcash_primitives::transaction::StakingAction, zebra_chain::transaction::Hash)],
    height: zebra_chain::block::Height,
    non_finalized_chain: &Chain,
    finalized_state: &ZebraDb,
) -> Vec<usize> {
    InBlockBonds::default().skip_invalid(staking_actions, height, non_finalized_chain, finalized_state)
}

/// [`invalid_staking_actions`] on a chain that has finalized `finalized_height`, whatever its
/// blocks cite.
#[cfg(test)]
pub(crate) fn invalid_staking_actions_when_finalized(
    staking_actions: &[(zcash_primitives::transaction::StakingAction, zebra_chain::transaction::Hash)],
    height: zebra_chain::block::Height,
    finalized_height: Option<zebra_chain::block::Height>,
    non_finalized_chain: &Chain,
    finalized_state: &ZebraDb,
) -> Vec<usize> {
    let in_block = InBlockBonds { chain_finalized_height: finalized_height.into(), ..Default::default() };
    in_block.skip_invalid(staking_actions, height, non_finalized_chain, finalized_state)
}

/// What the staking actions earlier in a block have done, layered over the chain the block
/// extends. `apply` validates an action against it and then records the action, and leaves it
/// unchanged when the action is rejected.
#[derive(Default)]
struct InBlockBonds {
    // bond key -> the bond it names after in-block actions, or `None` once it is withdrawn
    bonds: HashMap<BondKey, Option<(Bond, BondStatusInChain)>>,
    // The chain's staking pool with this block's earlier actions applied, from the block's first
    // conversion on: a bank reads what the commit will read, which earlier actions in the block
    // can move by a zat. Before a conversion no bank can have changed since the block's parent,
    // and the chain's pool is read, uncopied. The block's own commission is paid after its
    // transactions, so it never funds them.
    pool: Option<crate::service::staking_pool::StakingPool>,
    // The actions that passed before the block's first conversion, which the pool is copied with.
    passed: Vec<zcash_primitives::transaction::StakingAction>,
    // the extended chain's finalized height, read at the block's first withdrawal
    chain_finalized_height: std::cell::OnceCell<Option<zebra_chain::block::Height>>,
    // identity -> hot key after in-block certificates, so a second certificate for one identity
    // in a block must be above the first, and a conversion after a certificate is authorized by
    // its key
    hot_keys: HashMap<PubKeyID, zcash_primitives::bft::hot_key::PublishedHotKey>,
    // finalizer -> its last conversion after in-block conversions, so a second conversion of its
    // rewards in a block must name the first
    last_conversions: HashMap<PubKeyID, TxId>,
}

/// The finalized height of the chain `chain` ends, or of the finalized state when `chain` is
/// `None` or empty: `candidate` of its tip (Local finality in the Trailing Finality ZIP), which the tip's own bft pointer
/// determines, and not this node's `fin`. `None` while that pointer finalizes nothing.
pub(crate) fn chain_finalized_height(chain: Option<&Chain>, finalized_state: &ZebraDb) -> Option<zebra_chain::block::Height> {
    let sigma = finalized_state.network().crosslink_parameters().bc_confirmation_depth_sigma;
    let bft = crate::new_network::bft::bft_chain().read().unwrap();
    crate::new_network::fin::chain_candidate(
        &bft, chain, finalized_state, sigma, network_trace::citation::Lookup::Withdrawal,
    ).map(|(height, _)| height)
}

/// The hot key `identity` last published on `chain`, or on the finalized state when `chain` is
/// `None`.
pub fn published_hot_key(
    identity: &PubKeyID,
    chain: Option<&Chain>,
    finalized_state: &ZebraDb,
) -> Option<zcash_primitives::bft::hot_key::PublishedHotKey> {
    chain
        .and_then(|chain| chain.hot_keys.get(identity).cloned())
        .or_else(|| finalized_state.finalizer_hot_key(identity))
}

/// The txid of the last conversion of `finalizer`'s rewards on `chain`, or on the finalized state
/// when `chain` is `None`; [`TxId::NULL`] if it has converted none.
pub fn last_reward_conversion(finalizer: &PubKeyID, chain: Option<&Chain>, finalized_state: &ZebraDb) -> TxId {
    chain
        .and_then(|chain| chain.last_conversions.get(finalizer).copied())
        .unwrap_or_else(|| finalized_state.finalizer_last_conversion(finalizer))
}

/// Refuses a certificate of `key_version` for `identity` unless it supersedes `in_force`, the
/// version in force ([`zcash_primitives::bft::hot_key::supersedes`], D5). Blocks and templates
/// apply this through [`validate_bonds`] and [`invalid_staking_actions`], and the
/// mempool at the tip.
pub fn check_hot_key_version(identity: PubKeyID, key_version: u64, in_force: Option<u64>) -> Result<(), ValidateContextError> {
    match in_force {
        Some(in_force) if !zcash_primitives::bft::hot_key::supersedes(key_version, Some(in_force)) => {
            Err(ValidateContextError::StaleHotKeyCertificate { identity, key_version, in_force })
        }
        _ => Ok(()),
    }
}

/// Refuses a certificate for `identity` unless it has stake (`staked`) where the certificate's
/// block extends the chain: an active bond targets it or its reward bank is non-empty. An
/// identity with no stake has nothing a hot key could seat. Blocks and templates apply this
/// through [`validate_bonds`] and [`invalid_staking_actions`], after the block's
/// earlier actions, and the mempool against the chain the next block extends ([`has_stake`]).
pub fn check_hot_key_staked(identity: PubKeyID, staked: bool) -> Result<(), ValidateContextError> {
    if staked {
        Ok(())
    } else {
        Err(ValidateContextError::UnstakedHotKeyCertificate { identity })
    }
}

/// Whether `identity` has stake on `chain`, which carries every bond and bank the finalized state
/// holds as well as its own: an active bond targets it or its bank reads at least one zat. An
/// active bond counts whatever it reads, since a fresh bond of one zat can read 0; such an
/// identity is in no snapshot row (`Chain::staked_identities`) until its stake reads a zat.
pub fn has_stake(identity: &PubKeyID, chain: &Chain, finalized_state: &ZebraDb) -> bool {
    InBlockBonds::default().has_stake(identity, chain, finalized_state)
}

/// Refuses a reward conversion of `amount_zats` from `finalizer`'s bank into the bond `bond_key`
/// unless `names` is `last_conversion`, `finalizer`'s last conversion where the conversion's block
/// extends the chain ([`last_reward_conversion`]), and `signature` is the authorization ([`zcash_primitives::bft::verify_finalizer_reward_conversion`])
/// by `published`, the hot key `finalizer` last published as the chain the conversion's block
/// extends holds it (`None` when it has published none), on the chain whose genesis block hash is
/// `chain_id`. A hot key it has replaced, or any other key, authorizes nothing. Blocks and
/// templates apply this through [`validate_bonds`] and [`invalid_staking_actions`],
/// after the block's earlier certificates and conversions, and the mempool at the tip.
#[allow(clippy::too_many_arguments)]
pub fn check_reward_conversion_authorized(
    chain_id: &[u8; 32],
    finalizer: PubKeyID,
    bond_key: &zcash_primitives::bft::BondKey,
    amount_zats: u64,
    names: TxId,
    last_conversion: TxId,
    signature: &zcash_primitives::bft::scheme::TaggedSignature,
    published: Option<&zcash_primitives::bft::hot_key::PublishedHotKey>,
) -> Result<(), ValidateContextError> {
    if names != last_conversion {
        return Err(ValidateContextError::UnauthorizedRewardConversion { finalizer, reason: "it does not name the finalizer's last conversion" });
    }
    let Some(published) = published else {
        return Err(ValidateContextError::UnauthorizedRewardConversion { finalizer, reason: "it has published no hot key" });
    };
    if !zcash_primitives::bft::verify_finalizer_reward_conversion(&published.hot_key, chain_id, finalizer, bond_key, amount_zats, names, signature) {
        return Err(ValidateContextError::UnauthorizedRewardConversion {
            finalizer,
            reason: "the signature is not its current hot key's over this chain, bond key, amount and last conversion",
        });
    }
    Ok(())
}

impl InBlockBonds {
    /// Copies the chain's staking pool and applies the block's earlier actions to it, once: the
    /// block's first conversion reads a bank from it.
    fn copy_pool(&mut self, non_finalized_chain: &Chain) {
        if self.pool.is_none() {
            let chain_id = non_finalized_chain.network().genesis_hash().0;
            let mut pool = non_finalized_chain.staking_pool.0.clone();
            for action in self.passed.drain(..) {
                crate::service::staking_pool::apply_staking_action(&mut pool, &chain_id, &action);
            }
            self.pool = Some(pool);
        }
    }

    fn skip_invalid(
        mut self,
        staking_actions: &[(zcash_primitives::transaction::StakingAction, zebra_chain::transaction::Hash)],
        height: zebra_chain::block::Height,
        non_finalized_chain: &Chain,
        finalized_state: &ZebraDb,
    ) -> Vec<usize> {
        let mut invalid = Vec::new();
        for (i, (staking_action, transaction_hash)) in staking_actions.iter().enumerate() {
            if self.apply(staking_action, *transaction_hash, height, non_finalized_chain, finalized_state).is_err() {
                invalid.push(i);
            }
        }
        invalid
    }

    /// The hot key `identity` last published, after this block's earlier certificates.
    fn published_hot_key(
        &self,
        identity: &PubKeyID,
        non_finalized_chain: &Chain,
        finalized_state: &ZebraDb,
    ) -> Option<zcash_primitives::bft::hot_key::PublishedHotKey> {
        self.hot_keys.get(identity).cloned().or_else(|| published_hot_key(identity, Some(non_finalized_chain), finalized_state))
    }

    /// `finalizer`'s bank, after this block's earlier actions. The chain's staking pool is
    /// seeded from the finalized state, so it alone is authoritative.
    fn bank(&self, finalizer: &PubKeyID, non_finalized_chain: &Chain, _finalized_state: &ZebraDb) -> u64 {
        match &self.pool {
            Some(pool) => pool.bank(*finalizer),
            None => non_finalized_chain.staking_pool.bank(*finalizer),
        }
    }

    /// Whether `identity` has stake after this block's earlier actions: an active bond targets it
    /// or its bank reads at least one zat, as for [`has_stake`]. A conversion that empties
    /// the bank makes a bond targeting the identity, which a later redelegate or unbond in the
    /// block may take away.
    fn has_stake(&self, identity: &PubKeyID, non_finalized_chain: &Chain, finalized_state: &ZebraDb) -> bool {
        self.has_active_bond(identity, non_finalized_chain) || self.bank(identity, non_finalized_chain, finalized_state) != 0
    }

    /// Whether an active bond targets `identity`, after this block's earlier actions: one it
    /// created, or one of `non_finalized_chain`'s that it left active, each at its target after
    /// the block's redelegates. The chain carries every bond the finalized state holds.
    fn has_active_bond(&self, identity: &PubKeyID, non_finalized_chain: &Chain) -> bool {
        let stakes = |(bond, status): &(Bond, BondStatusInChain)| {
            matches!(status, BondStatusInChain::Active) && bond.target_finalizer == *identity
        };
        self.bonds.values().flatten().any(stakes)
            || non_finalized_chain.bonds.iter().any(|(bond_key, bond)| !self.bonds.contains_key(bond_key) && stakes(bond))
    }

    /// The live bond `bond_key` names after this block's earlier actions. The chain carries every
    /// live bond the finalized state holds, so a key it lacks names none, even while the finalized
    /// state still holds a bond the chain has withdrawn or burned.
    fn bond(&self, bond_key: &BondKey, non_finalized_chain: &Chain) -> Option<(Bond, BondStatusInChain)> {
        match self.bonds.get(bond_key) {
            Some(bond) => *bond,
            None => non_finalized_chain.bonds.get(bond_key).copied(),
        }
    }

    /// A hot-key certificate's version must be above the one in force for its identity, after
    /// this block's earlier certificates ([`check_hot_key_version`]), and its identity must have
    /// stake, after this block's earlier actions ([`check_hot_key_staked`]). The
    /// certificate's own rules (chain, cold key, cold signature) need no state and are checked
    /// with the transaction.
    fn apply_hot_key_certificate(
        &mut self,
        certificate: &zcash_primitives::bft::hot_key::HotKeyCertificate,
        non_finalized_chain: &Chain,
        finalized_state: &ZebraDb,
    ) -> Result<(), ValidateContextError> {
        let identity = PubKeyID(certificate.identity());
        let in_force = self.published_hot_key(&identity, non_finalized_chain, finalized_state).map(|published| published.key_version);
        check_hot_key_version(identity, certificate.key_version, in_force)?;
        check_hot_key_staked(identity, self.has_stake(&identity, non_finalized_chain, finalized_state))?;
        self.hot_keys.insert(identity, certificate.published());
        Ok(())
    }

    fn apply(
        &mut self,
        staking_action: &zcash_primitives::transaction::StakingAction,
        transaction_hash: zebra_chain::transaction::Hash,
        height: zebra_chain::block::Height,
        non_finalized_chain: &Chain,
        finalized_state: &ZebraDb,
    ) -> Result<(), ValidateContextError> {
        use zcash_primitives::transaction::StakingActionKind;

        // A certificate names no bond, so none of the bond rules below apply to it.
        if let Some(certificate) = staking_action.hot_key_certificate() {
            return self.apply_hot_key_certificate(certificate, non_finalized_chain, finalized_state);
        }

        let bond_key = staking_action.bond_key().expect("every action but a hot-key certificate names a bond");

        let current = self.bond(&bond_key, non_finalized_chain);
        // Nothing reads the index of an action's own block.
        let location = TransactionLocation::from_usize(height, 0);

        // A bond is a single unspent output, and an action on it must spend its current txid.
        if let Some(spends) = staking_action.spends() {
            match current {
                Some((bond, _status)) if bond.bond_txid == spends => {}
                Some((bond, _status)) => {
                    return Err(ValidateContextError::InvalidBond(format!(
                        "action spends bond txid {:?}, but the bond's current txid is {:?}: {:?}",
                        spends, bond.bond_txid, bond_key
                    )));
                }
                None => {
                    return Err(ValidateContextError::InvalidBond(format!(
                        "action spends bond txid {:?} of a bond that does not exist: {:?}",
                        spends, bond_key
                    )));
                }
            }
        }

        // A finalizer address names an identity only when its work stamp passes on this chain:
        // the identity the stake belongs to is derived from `K` and `r`, and `r` comes only from
        // the cold seed, so stake can name an existing identity only through the address its
        // finalizer published. Redelegate's `from_finalizer` must pass too.
        let chain_id = non_finalized_chain.network().genesis_hash().0;
        for address in [staking_action.target_finalizer_address(), staking_action.from_finalizer_address()].into_iter().flatten() {
            if address.checked_identity(&chain_id).is_none() {
                return Err(ValidateContextError::InvalidBond(format!(
                    "finalizer address whose work stamp fails on this chain: {:?}",
                    address
                )));
            }
        }

        if !staking_action.amount_is_valid() {
            return Err(ValidateContextError::InvalidBond(format!(
                "bond amount {} is not a power of 10 zats: {:?}",
                staking_action.amount_zats(), bond_key
            )));
        }

        match staking_action.kind() {
            StakingActionKind::Create => {
                // Check that no live bond has the key
                validate_create(bond_key, current)?;

                // Track this new bond for subsequent validation in this block
                let amount =
                    zebra_chain::amount::Amount::try_from(staking_action.amount_zats())
                        .map_err(|e| {
                            ValidateContextError::InvalidBond(format!(
                                "invalid bond amount: {:?}",
                                e
                            ))
                        })?;
                let target_finalizer = staking_action.target_finalizer(&chain_id);
                let bond = Bond::new(
                    amount,
                    target_finalizer,
                    location,
                    TxId::from(transaction_hash),
                );
                self.bonds.insert(bond_key, Some((bond, BondStatusInChain::Active)));
            }
            StakingActionKind::Unbond => {
                // Check that bond exists and is active
                let (bond, status) = current.expect(SPENT_BOND_EXISTS);
                validate_bond_for_unbonding(bond_key, height, &bond, &status, non_finalized_chain)?;

                let bond = Bond { bond_txid: TxId::from(transaction_hash), ..bond };
                self.bonds.insert(bond_key, Some((bond, BondStatusInChain::Unbonding { unbonded_at: location })));
            }
            StakingActionKind::Withdraw => {
                // A withdrawal also waits for the chain the block extends to finalize past its
                // unbonding, so it cannot happen while finality is stalled. The extended chain,
                // not the block, so the mempool's check at the tip is exactly the next block's.
                let finality = zcash_primitives::bft::WITHDRAWAL_FINALITY
                    .map(|rule| ChainFinality {
                        rule,
                        finalized_height: *self
                            .chain_finalized_height
                            .get_or_init(|| chain_finalized_height(Some(non_finalized_chain), finalized_state)),
                    });

                // Check that bond exists, is unbonding, and withdrawal amount matches bond amount
                let (bond, status) = current.expect(SPENT_BOND_EXISTS);
                validate_bond_for_withdrawal(
                    bond_key,
                    height,
                    staking_action.amount_zats(),
                    finality,
                    &bond,
                    &status,
                    non_finalized_chain,
                )?;

                self.bonds.insert(bond_key, None);
            }
            StakingActionKind::Redelegate => {
                // Check that bond exists and is active
                let (bond, status) = current.expect(SPENT_BOND_EXISTS);
                validate_bond_for_redelegate(bond_key, &status)?;

                // `from_finalizer` must name the bond's actual current
                // target (in-block redelegates and creates included). This
                // keeps every bond's target derivable by replaying
                // transactions forward or backward.
                let from_pk = staking_action
                    .from_finalizer_address()
                    .expect("redelegate carries from_finalizer")
                    .identity(&chain_id);
                let current_target = bond.target_finalizer;
                if from_pk != current_target {
                    return Err(ValidateContextError::InvalidBond(format!(
                        "redelegate from_finalizer {} does not match bond's current target {}: {:?}",
                        from_pk, current_target, bond_key
                    )));
                }
                let bond = Bond {
                    target_finalizer: staking_action.target_finalizer(&chain_id),
                    bond_txid: TxId::from(transaction_hash),
                    ..bond
                };
                self.bonds.insert(bond_key, Some((bond, status)));
            }
            StakingActionKind::ConvertFinalizerReward => {
                // It names the finalizer's last conversion, the finalizer's current hot key
                // authorized it, the new bond key is fresh, and the bank covers it.
                if let zcash_primitives::transaction::StakingAction::ConvertFinalizerReward {
                    this_finalizer, amount_zats, last_conversion, finalizer_signature, ..
                } = staking_action
                {
                    let published = self.published_hot_key(this_finalizer, non_finalized_chain, finalized_state);
                    check_reward_conversion_authorized(
                        &non_finalized_chain.network().genesis_hash().0,
                        *this_finalizer,
                        &bond_key,
                        *amount_zats,
                        *last_conversion,
                        self.last_conversions
                            .get(this_finalizer)
                            .copied()
                            .unwrap_or_else(|| last_reward_conversion(this_finalizer, Some(non_finalized_chain), finalized_state)),
                        finalizer_signature,
                        published.as_ref(),
                    )?;
                }
                validate_create(bond_key, current)?;

                let amount_zats = staking_action.amount_zats();
                if amount_zats == 0 {
                    return Err(ValidateContextError::InvalidBond(format!(
                        "finalizer reward conversion of zero zats: {:?}",
                        bond_key
                    )));
                }
                let finalizer = staking_action.target_finalizer(&chain_id);
                self.copy_pool(non_finalized_chain);
                let bank = self.bank(&finalizer, non_finalized_chain, finalized_state);
                if bank < amount_zats {
                    return Err(ValidateContextError::InvalidBond(format!(
                        "finalizer {} reward bank {} cannot cover conversion of {}: {:?}",
                        finalizer, bank, amount_zats, bond_key
                    )));
                }
                let amount = zebra_chain::amount::Amount::try_from(amount_zats)
                    .map_err(|e| ValidateContextError::InvalidBond(format!("invalid bond amount: {:?}", e)))?;
                self.last_conversions.insert(finalizer, TxId::from(transaction_hash));
                let bond = Bond::new(
                    amount,
                    finalizer,
                    location,
                    TxId::from(transaction_hash),
                );
                self.bonds.insert(bond_key, Some((bond, BondStatusInChain::Active)));
            }
            StakingActionKind::Null => {}
            StakingActionKind::PublishHotKey => unreachable!("a certificate returned above"),
        }

        match &mut self.pool {
            Some(pool) => {
                crate::service::staking_pool::apply_staking_action(pool, &chain_id, staking_action);
            }
            None => self.passed.push(staking_action.clone()),
        }

        Ok(())
    }
}

const SPENT_BOND_EXISTS: &str = "an action on a bond spends its current txid, so the bond exists";

/// Validates Create and ConvertFinalizerReward: ensures no live bond has the bond key.
fn validate_create(bond_key: BondKey, current: Option<(Bond, BondStatusInChain)>) -> Result<(), ValidateContextError> {
    if current.is_some() {
        return Err(ValidateContextError::InvalidBond(format!(
            "duplicate bond: a live bond has this key: {:?}",
            bond_key
        )));
    }

    Ok(())
}

/// Rejects an action on a bond at `height` when the bond's previous action, at `last_action`, is
/// less than the network's staking action delay earlier.
fn validate_staking_action_delay(
    bond_key: BondKey,
    height: zebra_chain::block::Height,
    last_action: zebra_chain::block::Height,
    non_finalized_chain: &Chain,
) -> Result<(), ValidateContextError> {
    let action_delay = non_finalized_chain.network().crosslink_parameters().staking.action_delay;

    if height.0 < last_action.0.saturating_add(action_delay) {
        return Err(ValidateContextError::InvalidBond(format!(
            "staking action delay not met: last action at height {}, this one at {}, {} blocks required: {:?}",
            last_action.0, height.0, action_delay, bond_key
        )));
    }
    Ok(())
}

/// Validates Unbond: ensures the bond is active, and was created at least
/// the network's staking action delay before `height`.
fn validate_bond_for_unbonding(
    bond_key: BondKey,
    height: zebra_chain::block::Height,
    bond: &Bond,
    status: &BondStatusInChain,
    non_finalized_chain: &Chain,
) -> Result<(), ValidateContextError> {
    match status {
        BondStatusInChain::Active => validate_staking_action_delay(bond_key, height, bond.created_at.height, non_finalized_chain),
        BondStatusInChain::Unbonding { .. } => Err(ValidateContextError::InvalidBond(format!(
            "bond is already unbonding: {:?}",
            bond_key
        ))),
    }
}

/// The withdrawal finality rule in force and what the chain a block extends has finalized.
#[derive(Clone, Copy, Debug)]
struct ChainFinality {
    rule: zcash_primitives::bft::WithdrawalFinality,
    /// `None` while the chain finalizes nothing.
    finalized_height: Option<zebra_chain::block::Height>,
}

/// Rejects a withdrawal of a bond unbonded at `unbonded_at` unless the chain it extends has
/// finalized the height `rule` requires. A chain that finalizes nothing, because BFT has not
/// started or its pointer names no snapshot, holds every withdrawal.
fn validate_withdrawal_finality(
    bond_key: BondKey,
    unbonded_at: zebra_chain::block::Height,
    ChainFinality { rule, finalized_height }: ChainFinality,
    non_finalized_chain: &Chain,
) -> Result<(), ValidateContextError> {
    let staking = non_finalized_chain.network().crosslink_parameters().staking;
    let required = zebra_chain::block::Height(staking.withdrawal_required_finalized(rule, unbonded_at.0));

    match finalized_height {
        Some(finalized_height) if finalized_height >= required => Ok(()),
        _ => Err(ValidateContextError::InvalidBond(format!(
            "withdrawal waits for finality: unbonded at height {}, the chain has finalized {:?}, and must finalize {} ({:?}): {:?}",
            unbonded_at.0, finalized_height.map(|height| height.0), required.0, rule, bond_key
        ))),
    }
}

/// Validates Withdraw: ensures the bond is unbonding, was unbonded at least
/// the network's staking action delay before `height`, and the amount matches. With `finality`
/// given, the chain must also have finalized far enough past the unbonding; see
/// [`validate_withdrawal_finality`].
fn validate_bond_for_withdrawal(
    bond_key: BondKey,
    height: zebra_chain::block::Height,
    withdrawal_amount: u64,
    finality: Option<ChainFinality>,
    bond: &Bond,
    status: &BondStatusInChain,
    non_finalized_chain: &Chain,
) -> Result<(), ValidateContextError> {
    let BondStatusInChain::Unbonding { unbonded_at } = status else {
        return Err(ValidateContextError::InvalidBond(format!(
            "bond must be unbonded before withdrawal: {:?}",
            bond_key
        )));
    };

    // Validate that withdrawal amount matches bond amount
    let bond_amount: u64 = bond.amount.into();
    if withdrawal_amount != bond_amount {
        return Err(ValidateContextError::InvalidBond(format!(
            "withdrawal amount {} does not match bond amount {}: {:?}",
            withdrawal_amount, bond_amount, bond_key
        )));
    }
    validate_staking_action_delay(bond_key, height, unbonded_at.height, non_finalized_chain)?;
    if let Some(finality) = finality {
        validate_withdrawal_finality(bond_key, unbonded_at.height, finality, non_finalized_chain)?;
    }
    Ok(())
}

/// Validates Redelegate: ensures the bond is active.
fn validate_bond_for_redelegate(bond_key: BondKey, status: &BondStatusInChain) -> Result<(), ValidateContextError> {
    match status {
        BondStatusInChain::Active => Ok(()),
        BondStatusInChain::Unbonding { .. } => Err(ValidateContextError::InvalidBond(format!(
            "cannot redelegate unbonding bond: {:?}",
            bond_key
        ))),
    }
}

#[cfg(test)]
mod tests {
    use zcash_primitives::bft::FinalizerAddress;
    use zcash_primitives::transaction::STAKING_ACTION_DELAY;
    use zebra_chain::{
        amount::Amount, block::Height, parallel::tree::NoteCommitmentTrees, parameters::Network,
        value_balance::ValueBalance,
    };

    use super::*;
    use crate::{
        service::finalized_state::{
            disk_format::BondStatus,
            FinalizedState,
        },
        Config,
    };
    use zcash_primitives::bft::BondSalt;

    const KEY: BondKey = BondKey::from_blincs([1; BondKey::BLINCS_KEY_BYTES]);

    /// A txid whose bytes start with `key`'s: an action that cites its bond by key, not by the
    /// txid it spends.
    fn key_bytes_as_txid(key: BondKey) -> TxId {
        let mut bytes = [0; 32];
        bytes[..BondKey::BYTES].copy_from_slice(key.as_bytes());
        TxId::from_bytes(bytes)
    }
    const CREATED: u32 = 100;
    /// The current txid of [`bond`].
    const SPENT: TxId = TxId::from_bytes([9; 32]);

    fn loc(height: u32) -> TransactionLocation {
        TransactionLocation::from_usize(Height(height), 1)
    }

    fn bond() -> Bond {
        Bond::new(Amount::try_from(1000u64).unwrap(), PubKeyID([7; 32]), loc(CREATED), SPENT)
    }

    fn chain_with(status: BondStatus) -> Chain {
        Chain::new(
            &Network::Mainnet,
            Height(CREATED),
            NoteCommitmentTrees::default(),
            Default::default(),
            ValueBalance::zero(),
            [(KEY, bond(), status)],
            crate::service::staking_pool::ChainStakingPool::seeded(&Network::Mainnet, [(KEY, bond(), status)], []),
            std::iter::empty(),
        )
    }

    fn finalized_state() -> FinalizedState {
        FinalizedState::new(
            &Config::ephemeral(),
            &Network::Mainnet,
        )
        .expect("opening an ephemeral database should succeed")
    }

    /// [`invalid_staking_actions`] with the `i`th action in a transaction whose hash is `i + 1`
    /// in every byte.
    fn invalid_in_order(
        staking_actions: &[zcash_primitives::transaction::StakingAction],
        height: Height,
        chain: &Chain,
        finalized_state: &ZebraDb,
    ) -> Vec<usize> {
        let staking_actions: Vec<_> = staking_actions
            .iter()
            .enumerate()
            .map(|(i, staking_action)| (staking_action.clone(), tx_hash(i)))
            .collect();
        invalid_staking_actions(&staking_actions, height, chain, finalized_state)
    }

    fn tx_hash(i: usize) -> zebra_chain::transaction::Hash {
        zebra_chain::transaction::Hash([i as u8 + 1; 32])
    }

    /// Observe contextual admission with independently specified fixture stake facts.
    fn observe_hot_key(
        case: &str,
        (active_bond, bank_positive): (bool, bool),
        actions: &[zcash_primitives::transaction::StakingAction],
        height: Height,
        chain: &Chain,
        db: &ZebraDb,
    ) -> Result<(), ValidateContextError> {
        let (last, prefix) = actions.split_last().expect("case must end in a certificate");
        let certificate = last.hot_key_certificate().expect("last action publishes a key");
        let identity = PubKeyID(certificate.identity());
        let mut state = InBlockBonds::default();
        for (index, action) in prefix.iter().enumerate() {
            state.apply(action, tx_hash(index), height, chain, db).expect("prefix is valid");
        }
        let before = state.published_hot_key(&identity, chain, db);
        let outcome = state.apply(last, tx_hash(prefix.len()), height, chain, db);
        let after = state.published_hot_key(&identity, chain, db);
        if outcome.is_ok() {
            assert_eq!(after, Some(certificate.published()), "{case}");
        } else {
            assert_eq!(after, before, "{case}");
        }
        let version = |key: Option<zcash_primitives::bft::hot_key::PublishedHotKey>| {
            key.map_or_else(|| "-".to_owned(), |key| key.key_version.to_string())
        };
        println!(
            "\nHotKeyContext {case} {} {} {} {} {} {}",
            version(before), certificate.key_version, u8::from(active_bond),
            u8::from(bank_positive), u8::from(outcome.is_ok()), version(after),
        );
        outcome
    }

    /// A finalizer address of `network` whose stamp passes, ground for `K` = `seed` x 32, and the
    /// identity it names there.
    fn address_on(network: &Network, seed: u8) -> (FinalizerAddress, PubKeyID) {
        let chain_id = network.genesis_hash().0;
        let (_, intent_secret) = zcash_primitives::bft::identity::grind_intent_secret(&[seed; 32], &chain_id, &[seed; 32]);
        let address = FinalizerAddress { cold_key_hash: [seed; 32], intent_secret };
        (address, address.identity(&chain_id))
    }

    /// A redelegate must spend the bond's current txid: the txid of the
    /// transaction that created the bond, then of the last action that spent it, and never the
    /// bond key. So a redelegate can't be mined twice, even after the bond is moved back to where it
    /// started.
    #[test]
    fn bond_actions_spend_the_bond_txid() {
        use zcash_primitives::transaction::StakingAction;

        const NEW_KEY: BondKey = BondKey::from_blincs([0x20; BondKey::BLINCS_KEY_BYTES]);
        let network = Network::new_regtest(Default::default());
        let (a, a_id) = address_on(&network, 1);
        let (b, b_id) = address_on(&network, 2);
        let spent = TxId::from(tx_hash(9));
        let bond = Bond::new(Amount::try_from(1000u64).unwrap(), a_id, loc(CREATED), spent);
        let mut chain = Chain::new(
            &network,
            Height(CREATED),
            NoteCommitmentTrees::default(),
            Default::default(),
            ValueBalance::zero(),
            [(KEY, bond, BondStatus::Active)],
            crate::service::staking_pool::ChainStakingPool::seeded(&network, [(KEY, bond, BondStatus::Active)], []),
            std::iter::empty(),
        );
        let finalized_state = finalized_state();
        let db = &finalized_state.db;
        let redelegate_of = |key, from: FinalizerAddress, to: FinalizerAddress, spends| StakingAction::Redelegate {
            unique_pubkey: key, signature: None, from_finalizer: from, to_finalizer: to, spends,
        };
        let redelegate = |from, to, spends| redelegate_of(KEY, from, to, spends);

        let at = Height(CREATED + 50);
        assert_eq!(invalid_in_order(&[redelegate(a, b, TxId::from_bytes([9; 32]))], at, &chain, db), vec![0]);
        assert_eq!(invalid_in_order(&[redelegate(a, b, key_bytes_as_txid(KEY))], at, &chain, db), vec![0]);
        assert_eq!(invalid_in_order(&[redelegate(a, b, spent)], at, &chain, db), Vec::<usize>::new());
        assert_eq!(invalid_in_order(&[redelegate_of(NEW_KEY, a, b, key_bytes_as_txid(NEW_KEY))], at, &chain, db), vec![0]);

        // A bond created earlier in the block starts at the create's txid, not at its key.
        let create = StakingAction::Create {
            amount_zats: 1000, unique_pubkey: NEW_KEY, bond_salt: BondSalt([0; 32]), tag: zcash_primitives::bft::BondTag([0; 32]), target_finalizer: a, signature: None,
        };
        assert_eq!(invalid_in_order(&[create.clone(), redelegate_of(NEW_KEY, a, b, key_bytes_as_txid(NEW_KEY))], at, &chain, db), vec![1]);
        assert_eq!(invalid_in_order(&[create.clone(), redelegate_of(NEW_KEY, a, b, TxId::from(tx_hash(0)))], at, &chain, db), Vec::<usize>::new());

        // In one block: there and back, each spending the last, and then the first one again.
        let there = redelegate(a, b, spent);
        let back = redelegate(b, a, TxId::from(tx_hash(0)));
        assert_eq!(invalid_in_order(&[there.clone(), back, there.clone()], at, &chain, db), vec![2]);

        // Across blocks: once mined, the bond's txid is the redelegate's txid, so the same
        // redelegate is refused after the bond is moved back.
        let mut mine = |target: PubKeyID, i| {
            let (bond, _status) = chain.bonds.get_mut(&KEY).unwrap();
            bond.target_finalizer = target;
            bond.bond_txid = TxId::from(tx_hash(i));
        };
        mine(b_id, 0);
        mine(a_id, 1);
        assert_eq!(invalid_in_order(&[there], Height(CREATED + 52), &chain, db), vec![0]);
        assert_eq!(invalid_in_order(&[redelegate(a, b, TxId::from(tx_hash(1)))], Height(CREATED + 52), &chain, db), Vec::<usize>::new());
    }

    #[test]
    fn unbonding_waits_for_the_delay_after_creation() {
        let chain = chain_with(BondStatus::Active);
        let unbond_at = |height| validate_bond_for_unbonding(KEY, Height(height), &bond(), &BondStatusInChain::Active, &chain);

        assert!(unbond_at(CREATED + STAKING_ACTION_DELAY - 1).is_err());
        assert!(unbond_at(CREATED + STAKING_ACTION_DELAY).is_ok());
    }

    #[test]
    fn withdrawal_waits_for_the_delay_after_unbonding() {
        let unbonded = CREATED + 400;
        let chain = chain_with(BondStatus::Unbonding { unbonded_at: loc(unbonded) });
        let status = BondStatusInChain::Unbonding { unbonded_at: loc(unbonded) };
        let withdraw_at = |height| validate_bond_for_withdrawal(KEY, Height(height), 1000, None, &bond(), &status, &chain);

        assert!(withdraw_at(unbonded + STAKING_ACTION_DELAY - 1).is_err());
        assert!(withdraw_at(unbonded + STAKING_ACTION_DELAY).is_ok());
    }

    /// A template keeps only the staking actions its block accepts. Actions are applied in order
    /// with the block's rules, and a rejected one is left out, so the next is checked without it.
    #[test]
    fn invalid_staking_actions_skips_each_rejected_action() {
        use zcash_primitives::transaction::StakingAction;

        let finalized_state = finalized_state();
        let chain = chain_with(BondStatus::Active);
        let unbond = |key| StakingAction::Unbond { unique_pubkey: key, signature: None, spends: SPENT };
        let height = Height(CREATED + STAKING_ACTION_DELAY);

        // An unknown bond, then a valid unbond, then the same bond unbonding a second time.
        let again = StakingAction::Unbond { unique_pubkey: KEY, signature: None, spends: TxId::from(tx_hash(1)) };
        let actions = [unbond(BondKey::from_blincs([9; BondKey::BLINCS_KEY_BYTES])), unbond(KEY), again];
        assert_eq!(invalid_in_order(&actions, height, &chain, &finalized_state.db), vec![0, 2]);

        // The staking action delay applies here too.
        let early = Height(CREATED + STAKING_ACTION_DELAY - 1);
        assert_eq!(invalid_in_order(&[unbond(KEY)], early, &chain, &finalized_state.db), vec![0]);
    }

    /// STAKING_AUDIT S3: a redelegate that is valid on its own is rejected after the same bond
    /// unbonds earlier in the block, because an unbonding bond keeps its target.
    #[test]
    fn redelegate_after_unbonding_in_the_same_block_is_rejected() {
        use zcash_primitives::transaction::StakingAction;

        let (from, from_id) = address_on(&Network::Mainnet, 1);
        let (to, _) = address_on(&Network::Mainnet, 2);
        let bond = Bond::new(Amount::try_from(1000u64).unwrap(), from_id, loc(CREATED), SPENT);
        let chain = Chain::new(
            &Network::Mainnet,
            Height(CREATED),
            NoteCommitmentTrees::default(),
            Default::default(),
            ValueBalance::zero(),
            [(KEY, bond, BondStatus::Active)],
            crate::service::staking_pool::ChainStakingPool::seeded(&Network::Mainnet, [(KEY, bond, BondStatus::Active)], []),
            std::iter::empty(),
        );
        let finalized_state = finalized_state();
        let height = Height(CREATED + STAKING_ACTION_DELAY);

        let redelegate = StakingAction::Redelegate { unique_pubkey: KEY, signature: None, from_finalizer: from, to_finalizer: to, spends: SPENT };
        let unbond = StakingAction::Unbond { unique_pubkey: KEY, signature: None, spends: SPENT };

        assert_eq!(invalid_in_order(&[redelegate], height, &chain, &finalized_state.db), Vec::<usize>::new());
        let after = StakingAction::Redelegate { unique_pubkey: KEY, signature: None, from_finalizer: from, to_finalizer: to, spends: TxId::from(tx_hash(0)) };
        assert_eq!(invalid_in_order(&[unbond, after], height, &chain, &finalized_state.db), vec![1]);
    }

    /// A new bond must be a power of 10 zats.
    #[test]
    fn new_bond_amount_must_be_a_power_of_10() {
        use zcash_primitives::transaction::{is_power_of_10, StakingAction};

        for (n, expected) in [(0, false), (1, true), (10, true), (11, false), (20, false), (1000, true), (10u64.pow(19), true), (u64::MAX, false)] {
            assert_eq!(is_power_of_10(n), expected, "{n}");
        }

        let network = Network::new_default_testnet();
        let finalized_state = finalized_state();
        let chain = Chain::new(
            &network,
            Height(CREATED),
            NoteCommitmentTrees::default(),
            Default::default(),
            ValueBalance::zero(),
            [(KEY, bond(), BondStatus::Active)],
            crate::service::staking_pool::ChainStakingPool::seeded(&network, [(KEY, bond(), BondStatus::Active)], []),
            std::iter::empty(),
        );
        let (target_finalizer, _) = address_on(&network, 1);
        let create = |amount_zats| StakingAction::Create {
            amount_zats, unique_pubkey: BondKey::from_blincs([2; BondKey::BLINCS_KEY_BYTES]), bond_salt: BondSalt([0; 32]), tag: zcash_primitives::bft::BondTag([0; 32]), target_finalizer, signature: None,
        };
        let invalid = |amount_zats| invalid_in_order(&[create(amount_zats)], Height(CREATED + 1), &chain, &finalized_state.db);

        assert_eq!(invalid(1500), vec![0]);
        assert_eq!(invalid(1000), Vec::<usize>::new());

        // Only a new bond is restricted: a conversion takes whatever the bank holds.
        let convert = StakingAction::ConvertFinalizerReward {
            unique_pubkey: BondKey::from_blincs([3; BondKey::BLINCS_KEY_BYTES]), signature: None, bond_salt: BondSalt([0; 32]), tag: zcash_primitives::bft::BondTag([0; 32]), this_finalizer: PubKeyID([4; 32]),
            amount_zats: 1500, last_conversion: TxId::NULL, finalizer_signature: zcash_primitives::bft::scheme::TaggedSignature::ed25519([0; 64]),
        };
        assert!(convert.amount_is_valid());
    }

    /// A bond, or a redelegate from or to an address, whose finalizer address fails its work stamp
    /// on the chain is refused; the same address with its ground `r` passes, and the bond belongs
    /// to the identity the address names.
    #[test]
    fn a_finalizer_address_whose_stamp_fails_is_refused() {
        use zcash_primitives::transaction::StakingAction;

        let network = Network::new_regtest(Default::default());
        let (honest, honest_id) = address_on(&network, 1);
        let mut failing = honest;
        failing.intent_secret[0] ^= 1;
        assert!(!failing.stamp_passes(&network.genesis_hash().0));
        // An address made for another chain fails here too.
        let (elsewhere, _) = address_on(&Network::Mainnet, 1);
        assert!(!elsewhere.stamp_passes(&network.genesis_hash().0));

        let finalized_state = finalized_state();
        let chain = Chain::new(
            &network,
            Height(CREATED),
            NoteCommitmentTrees::default(),
            Default::default(),
            ValueBalance::zero(),
            [(KEY, bond(), BondStatus::Active)],
            crate::service::staking_pool::ChainStakingPool::seeded(&network, [(KEY, bond(), BondStatus::Active)], []),
            std::iter::empty(),
        );
        let create = |target_finalizer| StakingAction::Create {
            amount_zats: 1000, unique_pubkey: BondKey::from_blincs([2; BondKey::BLINCS_KEY_BYTES]), bond_salt: BondSalt([0; 32]), tag: zcash_primitives::bft::BondTag([0; 32]), target_finalizer, signature: None,
        };
        let height = Height(CREATED + STAKING_ACTION_DELAY);
        let invalid = |action| invalid_in_order(&[action], height, &chain, &finalized_state.db);
        assert_eq!(invalid(create(failing)), vec![0]);
        assert_eq!(invalid(create(elsewhere)), vec![0]);
        assert_eq!(invalid(create(honest)), Vec::<usize>::new());
        assert_eq!(create(honest).target_finalizer(&network.genesis_hash().0), honest_id);

        let mut redelegate_chain = chain.clone();
        let spent = TxId::from(tx_hash(9));
        let redelegated = &mut redelegate_chain.bonds.get_mut(&KEY).unwrap().0;
        redelegated.target_finalizer = honest_id;
        redelegated.bond_txid = spent;
        let redelegate = |from_finalizer, to_finalizer| StakingAction::Redelegate {
            unique_pubkey: KEY, signature: None, from_finalizer, to_finalizer, spends: spent,
        };
        let invalid_redelegate = |action| invalid_in_order(&[action], height, &redelegate_chain, &finalized_state.db);
        assert_eq!(invalid_redelegate(redelegate(honest, failing)), vec![0]);
        assert_eq!(invalid_redelegate(redelegate(failing, honest)), vec![0]);
        assert_eq!(invalid_redelegate(redelegate(honest, honest)), Vec::<usize>::new());
    }

    /// A second withdrawal of one bond in a block must be rejected here: the commit expects each
    /// withdrawal to find its bond unbonding, and panics on the second.
    #[test]
    fn second_withdrawal_in_the_same_block_is_rejected() {
        use zcash_primitives::transaction::StakingAction;

        let unbonded = CREATED + 400;
        let chain = chain_with(BondStatus::Unbonding { unbonded_at: loc(unbonded) });
        let finalized_state = finalized_state();
        let height = Height(unbonded + STAKING_ACTION_DELAY);

        let withdraw = |spends| StakingAction::Withdraw { amount_zats: 1000, unique_pubkey: KEY, signature: None, spends };
        let actions = [(withdraw(SPENT), tx_hash(0)), (withdraw(TxId::from(tx_hash(0))), tx_hash(1))];
        let invalid = |finalized| invalid_staking_actions_when_finalized(&actions, height, finalized, &chain, &finalized_state.db);
        assert_eq!(invalid(Some(Height(unbonded + 1))), vec![1]);
        assert_eq!(invalid(Some(Height(unbonded))), vec![0, 1], "the unbonding is the last final block");
        assert_eq!(invalid(None), vec![0, 1], "nothing is final");
    }

    /// A slashfork's activation empties each slashed finalizer's reward bank along with burning
    /// the bonds on it (#297). The burn leaves pool totals unchanged. Later commission
    /// funds a conversion under the ordinary balance rules.
    #[test]
    fn slash_activation_empties_the_slashed_finalizers_bank() {
        use crate::service::finalized_state::zebra_db::bond::aggregate_stakes;
        use zcash_primitives::bft::{hot_key::{PublishedHotKey, NODE_HOT_KEY_SCHEME}, scheme::SecretKey, sign_finalizer_reward_conversion};
        use zcash_primitives::transaction::StakingAction;

        const SLASHED: PubKeyID = PubKeyID([7; 32]);
        const OTHER: PubKeyID = PubKeyID([8; 32]);
        assert_eq!(bond().target_finalizer, SLASHED);

        let finalized_state = finalized_state();
        let mut pools = ValueBalance::zero();
        pools.set_finalizer_rewards_amount(Amount::try_from(2000u64).unwrap());
        let mut chain = Chain::new(
            &Network::Mainnet,
            Height(CREATED),
            NoteCommitmentTrees::default(),
            Default::default(),
            pools,
            [(KEY, bond(), BondStatus::Active)],
            crate::service::staking_pool::ChainStakingPool::seeded(&Network::Mainnet, [(KEY, bond(), BondStatus::Active)], [(SLASHED, 1500), (OTHER, 500)]),
            std::iter::empty(),
        );
        // Each finalizer's current hot key authorizes its conversions.
        let hot = |finalizer: PubKeyID| SecretKey::derive(NODE_HOT_KEY_SCHEME, &finalizer.0, 0).unwrap();
        for finalizer in [SLASHED, OTHER] {
            chain.hot_keys.insert(finalizer, PublishedHotKey { key_version: 0, hot_key: hot(finalizer).public_key() });
        }
        let chain_id = Network::Mainnet.genesis_hash().0;
        let convert = |finalizer| StakingAction::ConvertFinalizerReward {
            unique_pubkey: BondKey::from_blincs([3; BondKey::BLINCS_KEY_BYTES]), signature: None, bond_salt: BondSalt([0; 32]), tag: zcash_primitives::bft::BondTag([0; 32]), this_finalizer: finalizer,
            amount_zats: 100,
            last_conversion: TxId::NULL,
            finalizer_signature: sign_finalizer_reward_conversion(&hot(finalizer), &chain_id, finalizer, &BondKey::from_blincs([3; BondKey::BLINCS_KEY_BYTES]), 100, TxId::NULL).unwrap(),
        };
        let height = Height(CREATED + 1);
        let stakes = |chain: &Chain| {
            let mut stakes = aggregate_stakes(std::iter::empty(), chain.staking_pool.stakes());
            stakes.sort();
            stakes
        };

        // Before the slash the bank funds a conversion and counts as stake.
        assert_eq!(invalid_in_order(&[convert(SLASHED)], height, &chain, &finalized_state.db), Vec::<usize>::new());
        assert_eq!(stakes(&chain), vec![(SLASHED, 2500), (OTHER, 500)]);

        // An activation at height 1 has an empty slash window, so the burn reads no blocks.
        let reverts = chain.apply_slash_burns(&finalized_state.db, &[SLASHED], Height(1));
        assert_eq!(reverts.bonds, vec![(KEY, (bond(), BondStatusInChain::Active))]);
        assert!(chain.bonds.is_empty());
        assert_eq!(reverts.banks, vec![SLASHED]);

        assert_eq!(chain.staking_pool.bank(SLASHED), 0);
        assert_eq!(chain.staking_pool.bank(OTHER), 500);
        assert_eq!(stakes(&chain), vec![(OTHER, 500)]);
        assert_eq!(invalid_in_order(&[convert(SLASHED)], height, &chain, &finalized_state.db), vec![0]);
        assert_eq!(invalid_in_order(&[convert(OTHER)], height, &chain, &finalized_state.db), Vec::<usize>::new());
        assert_eq!(chain.chain_value_pools.finalizer_rewards_amount(), Amount::<zebra_chain::amount::NonNegative>::try_from(2000u64).unwrap());

        // Only the new credit is available, regardless of the prior balance.
        const EMPTY: PubKeyID = PubKeyID([9; 32]);
        chain.hot_keys.insert(EMPTY, PublishedHotKey { key_version: 0, hot_key: hot(EMPTY).public_key() });
        let empty_burn = chain.apply_slash_burns(&finalized_state.db, &[EMPTY], Height(1));
        assert!(empty_burn.banks.is_empty());
        for key in [SLASHED, EMPTY] {
            chain.seed_bank(key, 99);
            assert_eq!(invalid_in_order(&[convert(key)], height, &chain, &finalized_state.db), vec![0]);
            chain.seed_bank(key, 1);
            assert!(invalid_in_order(&[convert(key)], height, &chain, &finalized_state.db).is_empty());
        }
    }

    /// A certificate is taken only while its identity has stake: an active bond targeting it, or a
    /// non-empty bank. Not with no bond, one targeting another identity or one unbonding, while
    /// its bank is empty or absent.
    #[test]
    fn a_hot_key_certificate_needs_stake_in_its_identity() {
        use zcash_primitives::bft::{
            hot_key::{HotKeyCertificate, NODE_HOT_KEY_SCHEME},
            identity::{cold_key_hash, identity_of},
            scheme::{ColdSecretKey, SecretKey},
        };
        use zcash_primitives::transaction::StakingAction;

        // Any intent commitment names an identity; this test checks no stamp.
        const INTENT_COMMITMENT: [u8; 32] = [0x53; 32];
        let cold = ColdSecretKey::from_cold_seed(&[0x50; 32]);
        let chain_id = Network::Mainnet.genesis_hash().0;
        let identity = PubKeyID(identity_of(&chain_id, &cold_key_hash(&cold.public_key()), &INTENT_COMMITMENT));
        let hot = SecretKey::derive(NODE_HOT_KEY_SCHEME, &[0x51; 32], 0).unwrap().public_key();
        let certificate = HotKeyCertificate::sign(chain_id, 0, hot, &cold, INTENT_COMMITMENT).unwrap();
        assert_eq!(certificate.identity(), identity.0);
        let publish = StakingAction::PublishHotKey(std::sync::Arc::new(certificate));
        let finalized_state = finalized_state();
        let height = Height(CREATED + 1);
        let chain_with_bond_and_bank = |target: PubKeyID, status: BondStatus, bank: Option<u64>| {
            Chain::new(
                &Network::Mainnet,
                Height(CREATED),
                NoteCommitmentTrees::default(),
                Default::default(),
                ValueBalance::zero(),
                [(KEY, Bond::new(Amount::try_from(1000u64).unwrap(), target, loc(CREATED), SPENT), status)],
                crate::service::staking_pool::ChainStakingPool::seeded(&Network::Mainnet, [(KEY, Bond::new(Amount::try_from(1000u64).unwrap(), target, loc(CREATED), SPENT), status)], bank.map(|bank| (identity, bank))),
                std::iter::empty(),
            )
        };
        let chain_with_bond = |target: PubKeyID, status: BondStatus| chain_with_bond_and_bank(target, status, None);
        let refusal = |case, stake, chain: &Chain| {
            observe_hot_key(case, stake, std::slice::from_ref(&publish), height, chain, &finalized_state.db).err()
        };
        let staked = |chain: &Chain| has_stake(&identity, chain, &finalized_state.db);

        let unbonded = chain_with_bond(PubKeyID([7; 32]), BondStatus::Active);
        assert!(!staked(&unbonded));
        let wrong_target = refusal("wrong-target", (false, false), &unbonded);
        assert!(
            matches!(wrong_target, Some(ValidateContextError::UnstakedHotKeyCertificate { identity: refused }) if refused == identity),
            "a bond targeting another identity: {wrong_target:?}",
        );
        let empty = Chain::new(
            &Network::Mainnet, Height(CREATED), NoteCommitmentTrees::default(),
            Default::default(), ValueBalance::zero(), std::iter::empty(),
            crate::service::staking_pool::new_staking_pool(&Network::Mainnet), std::iter::empty(),
        );
        assert!(refusal("no-stake", (false, false), &empty).is_some());
        assert_eq!(invalid_in_order(std::slice::from_ref(&publish), height, &unbonded, &finalized_state.db), vec![0]);

        let unbonding = chain_with_bond(identity, BondStatus::Unbonding { unbonded_at: loc(CREATED) });
        assert!(!staked(&unbonding));
        assert!(refusal("unbonding", (false, false), &unbonding).is_some(), "a bond that is unbonding");

        let empty_bank = chain_with_bond_and_bank(PubKeyID([7; 32]), BondStatus::Active, Some(0));
        assert!(!staked(&empty_bank));
        assert!(refusal("zero-bank", (false, false), &empty_bank).is_some(), "an empty bank");

        let bonded = chain_with_bond(identity, BondStatus::Active);
        assert!(staked(&bonded));
        assert_eq!(refusal("active-bond", (true, false), &bonded).map(|err| err.to_string()), None, "an active bond");
        assert_eq!(invalid_in_order(std::slice::from_ref(&publish), height, &bonded, &finalized_state.db), Vec::<usize>::new());

        let banked = chain_with_bond_and_bank(identity, BondStatus::Unbonding { unbonded_at: loc(CREATED) }, Some(1));
        assert!(staked(&banked));
        assert_eq!(refusal("positive-bank", (false, true), &banked).map(|err| err.to_string()), None, "a non-empty bank and no active bond");
        assert_eq!(invalid_in_order(std::slice::from_ref(&publish), height, &banked, &finalized_state.db), Vec::<usize>::new());
    }

    /// A chain holds no hot key for an identity it has not staked; a certificate for one is held to
    /// the version the finalized state has in force.
    #[test]
    fn a_hot_key_version_the_chain_does_not_hold_is_read_from_the_finalized_state() {
        use zcash_primitives::bft::{
            hot_key::{HotKeyCertificate, PublishedHotKey, NODE_HOT_KEY_SCHEME},
            identity::{cold_key_hash, identity_of},
            scheme::{ColdSecretKey, SecretKey},
        };
        use zcash_primitives::transaction::StakingAction;

        const INTENT_COMMITMENT: [u8; 32] = [0x63; 32];
        let cold = ColdSecretKey::from_cold_seed(&[0x60; 32]);
        let chain_id = Network::Mainnet.genesis_hash().0;
        let identity = PubKeyID(identity_of(&chain_id, &cold_key_hash(&cold.public_key()), &INTENT_COMMITMENT));
        let hot = |version| SecretKey::derive(NODE_HOT_KEY_SCHEME, &[0x61; 32], version).unwrap().public_key();
        let publish = |version: u64| {
            let certificate = HotKeyCertificate::sign(chain_id, version, hot(version as u32), &cold, INTENT_COMMITMENT).unwrap();
            StakingAction::PublishHotKey(std::sync::Arc::new(certificate))
        };
        let finalized_state = finalized_state();
        finalized_state
            .db
            .finalizer_hot_key_by_id_cf()
            .new_batch_for_writing()
            .zs_insert(&identity, &PublishedHotKey { key_version: 2, hot_key: hot(2) })
            .write_batch()
            .unwrap();
        let chain = Chain::new(
            &Network::Mainnet,
            Height(CREATED),
            NoteCommitmentTrees::default(),
            Default::default(),
            ValueBalance::zero(),
            [(KEY, Bond::new(Amount::try_from(1000u64).unwrap(), identity, loc(CREATED), SPENT), BondStatus::Active)],
            crate::service::staking_pool::ChainStakingPool::seeded(&Network::Mainnet, [(KEY, Bond::new(Amount::try_from(1000u64).unwrap(), identity, loc(CREATED), SPENT), BondStatus::Active)], []),
            std::iter::empty(),
        );
        assert!(chain.hot_keys.is_empty());
        let height = Height(CREATED + 1);
        assert_eq!(invalid_in_order(&[publish(1)], height, &chain, &finalized_state.db), vec![0], "below version 2 in force");
        assert_eq!(invalid_in_order(&[publish(3)], height, &chain, &finalized_state.db), Vec::<usize>::new(), "above it");
        let check = |case, actions: &[StakingAction]| {
            observe_hot_key(case, (true, false), actions, height, &chain, &finalized_state.db)
        };
        let v3 = publish(3);
        for (case, actions, accepted) in [
            ("finalized-lower", vec![publish(1)], false),
            ("finalized-equal", vec![publish(2)], false),
            ("finalized-higher", vec![v3.clone()], true),
            ("earlier-version-lower", vec![v3.clone(), publish(2)], false),
            ("earlier-version-equal", vec![v3.clone(), v3.clone()], false),
            ("earlier-version-next", vec![v3, publish(4)], true),
        ] {
            assert_eq!(check(case, &actions).is_ok(), accepted, "{case}");
        }
    }

    /// A reward conversion is authorized only by the hot key its finalizer last published: as the
    /// chain the block extends holds it, or as a certificate earlier in the block replaces it.
    /// Not before the finalizer has published any, not by a key a later certificate replaced, not
    /// by another key, and not for another chain, bond key or amount. It must name the finalizer's
    /// last conversion: the chain's, or one earlier in the block.
    #[test]
    fn a_reward_conversion_is_authorized_only_by_the_current_hot_key() {
        use zcash_primitives::bft::{
            hot_key::{HotKeyCertificate, PublishedHotKey, NODE_HOT_KEY_SCHEME},
            identity::{cold_key_hash, identity_of},
            scheme::{ColdSecretKey, SecretKey},
            sign_finalizer_reward_conversion,
        };
        use zcash_primitives::transaction::StakingAction;

        // Any intent commitment names an identity; this test checks no stamp.
        const INTENT_COMMITMENT: [u8; 32] = [0x43; 32];
        let cold = ColdSecretKey::from_cold_seed(&[0x40; 32]);
        let chain_id = Network::Mainnet.genesis_hash().0;
        let finalizer = PubKeyID(identity_of(&chain_id, &cold_key_hash(&cold.public_key()), &INTENT_COMMITMENT));
        let hot = |version| SecretKey::derive(NODE_HOT_KEY_SCHEME, &[0x41; 32], version).unwrap();
        let other = SecretKey::derive(NODE_HOT_KEY_SCHEME, &[0x42; 32], 0).unwrap();
        let finalized_state = finalized_state();
        let mut pools = ValueBalance::zero();
        pools.set_finalizer_rewards_amount(Amount::try_from(1000u64).unwrap());
        // A bond targets the finalizer, so it may publish a certificate.
        let finalizer_bond = Bond::new(Amount::try_from(1000u64).unwrap(), finalizer, loc(CREATED), SPENT);
        let mut chain = Chain::new(
            &Network::Mainnet,
            Height(CREATED),
            NoteCommitmentTrees::default(),
            Default::default(),
            pools,
            [(KEY, bond(), BondStatus::Active), (BondKey::from_blincs([2; BondKey::BLINCS_KEY_BYTES]), finalizer_bond, BondStatus::Active)],
            crate::service::staking_pool::ChainStakingPool::seeded(&Network::Mainnet, [(KEY, bond(), BondStatus::Active), (BondKey::from_blincs([2; BondKey::BLINCS_KEY_BYTES]), finalizer_bond, BondStatus::Active)], [(finalizer, 1000)]),
            std::iter::empty(),
        );
        let height = Height(CREATED + 1);
        let convert_after = |key: &SecretKey, chain_id: &[u8; 32], amount_signed: u64, bond_key: BondKey, last_conversion: TxId| StakingAction::ConvertFinalizerReward {
            unique_pubkey: bond_key, signature: None, bond_salt: BondSalt([0; 32]), tag: zcash_primitives::bft::BondTag([0; 32]), this_finalizer: finalizer,
            amount_zats: 100,
            last_conversion,
            finalizer_signature: sign_finalizer_reward_conversion(key, chain_id, finalizer, &bond_key, amount_signed, last_conversion).unwrap(),
        };
        let convert_signed = |key: &SecretKey, chain_id: &[u8; 32], amount_signed: u64| convert_after(key, chain_id, amount_signed, BondKey::from_blincs([3; BondKey::BLINCS_KEY_BYTES]), TxId::NULL);
        let convert = |key: &SecretKey| convert_signed(key, &chain_id, 100);
        let invalid = |chain: &Chain, actions: &[StakingAction]| invalid_in_order(actions, height, chain, &finalized_state.db);

        assert_eq!(invalid(&chain, &[convert(&hot(0))]), vec![0], "no hot key published");
        chain.hot_keys.insert(finalizer, PublishedHotKey { key_version: 0, hot_key: hot(0).public_key() });
        assert_eq!(invalid(&chain, &[convert(&hot(0))]), Vec::<usize>::new(), "the current hot key");
        assert_eq!(invalid(&chain, &[convert(&other)]), vec![0], "another key");
        assert_eq!(invalid(&chain, &[convert_signed(&hot(0), &[0; 32], 100)]), vec![0], "another chain");
        assert_eq!(invalid(&chain, &[convert_signed(&hot(0), &chain_id, 99)]), vec![0], "another amount");

        chain.hot_keys.insert(finalizer, PublishedHotKey { key_version: 1, hot_key: hot(1).public_key() });
        assert_eq!(invalid(&chain, &[convert(&hot(0))]), vec![0], "a replaced hot key");
        assert_eq!(invalid(&chain, &[convert(&hot(1))]), Vec::<usize>::new(), "the new hot key");

        // A conversion names the finalizer's last one: the chain's, then the block's.
        let chained = |bond_key: u8, last_conversion: TxId| convert_after(&hot(1), &chain_id, 100, BondKey::from_blincs([bond_key; BondKey::BLINCS_KEY_BYTES]), last_conversion);
        assert_eq!(invalid(&chain, &[chained(3, TxId::NULL), chained(4, TxId::NULL)]), vec![1], "the first conversion again");
        assert_eq!(invalid(&chain, &[chained(3, TxId::NULL), chained(4, TxId::from(tx_hash(0)))]), Vec::<usize>::new(), "each names the one before");
        chain.last_conversions.insert(finalizer, SPENT);
        assert_eq!(invalid(&chain, &[chained(4, TxId::NULL)]), vec![0], "not the chain's last conversion");
        assert_eq!(invalid(&chain, &[chained(4, SPENT)]), Vec::<usize>::new(), "the chain's last conversion");
        chain.last_conversions.remove(&finalizer);

        // A certificate earlier in the block replaces the key for the conversions after it.
        let certificate = HotKeyCertificate::sign(chain_id, 2, hot(2).public_key(), &cold, INTENT_COMMITMENT).unwrap();
        assert_eq!(certificate.identity(), finalizer.0);
        let publish = StakingAction::PublishHotKey(std::sync::Arc::new(certificate));
        assert_eq!(invalid(&chain, &[publish.clone(), convert(&hot(1))]), vec![1], "replaced earlier in the block");
        assert_eq!(invalid(&chain, &[publish, convert(&hot(2))]), Vec::<usize>::new(), "published earlier in the block");
    }

    /// Within one block, a certificate sees the stake the actions before it leave, and none after
    /// it: refused before the bond that targets its identity, taken after it, and refused after a
    /// redelegate or unbond takes the only one away. A non-empty bank is stake too: taken with the
    /// bank alone, and refused once a conversion earlier in the block empties the bank into a bond
    /// that a redelegate then takes away.
    #[test]
    fn a_hot_key_certificate_sees_the_stake_of_earlier_actions_in_its_block() {
        use zcash_primitives::bft::{
            hot_key::{HotKeyCertificate, PublishedHotKey, NODE_HOT_KEY_SCHEME},
            identity::{cold_key_hash, grind_intent_secret, intent_commitment},
            scheme::{ColdSecretKey, SecretKey},
            sign_finalizer_reward_conversion,
        };
        use zcash_primitives::transaction::StakingAction;

        const NEW_KEY: BondKey = BondKey::from_blincs([0x70; BondKey::BLINCS_KEY_BYTES]);
        let network = Network::Mainnet;
        let chain_id = network.genesis_hash().0;
        let cold_seed = [0x71; 32];
        let cold = ColdSecretKey::from_cold_seed(&cold_seed);
        let cold_key_hash = cold_key_hash(&cold.public_key());
        // A bond names the identity through an address whose stamp passes, so the certificate
        // carries that address's intent commitment.
        let (_, intent_secret) = grind_intent_secret(&cold_seed, &chain_id, &cold_key_hash);
        let address = FinalizerAddress { cold_key_hash, intent_secret };
        let identity = address.identity(&chain_id);
        let (other, other_id) = address_on(&network, 2);
        let hot = SecretKey::derive(NODE_HOT_KEY_SCHEME, &[0x72; 32], 0).unwrap().public_key();
        let certificate = HotKeyCertificate::sign(chain_id, 0, hot, &cold, intent_commitment(&intent_secret)).unwrap();
        assert_eq!(certificate.identity(), identity.0);
        let publish = StakingAction::PublishHotKey(std::sync::Arc::new(certificate));

        let finalized_state = finalized_state();
        let chain_with_bond = |target: PubKeyID| {
            let bond = Bond::new(Amount::try_from(1000u64).unwrap(), target, loc(CREATED), SPENT);
            Chain::new(
                &network,
                Height(CREATED),
                NoteCommitmentTrees::default(),
                Default::default(),
                ValueBalance::zero(),
                [(KEY, bond, BondStatus::Active)],
                crate::service::staking_pool::ChainStakingPool::seeded(&network, [(KEY, bond, BondStatus::Active)], []),
                std::iter::empty(),
            )
        };
        let height = Height(CREATED + STAKING_ACTION_DELAY);
        let invalid = |chain: &Chain, actions: &[StakingAction]| invalid_in_order(actions, height, chain, &finalized_state.db);

        let create = StakingAction::Create {
            amount_zats: 1000, unique_pubkey: NEW_KEY, bond_salt: BondSalt([0; 32]), tag: zcash_primitives::bft::BondTag([0; 32]), target_finalizer: address, signature: None,
        };
        let unbonded = chain_with_bond(other_id);
        let check = |case, stake, chain: &Chain, actions: &[StakingAction]| {
            observe_hot_key(case, stake, actions, height, chain, &finalized_state.db).is_ok()
        };
        assert!(!check("before-create", (false, false), &unbonded, std::slice::from_ref(&publish)));
        assert_eq!(invalid(&unbonded, &[publish.clone(), create.clone()]), vec![0], "the certificate before its bond");
        assert!(check("after-create", (true, false), &unbonded, &[create, publish.clone()]));

        let redelegate = |from, to| StakingAction::Redelegate { unique_pubkey: KEY, signature: None, from_finalizer: from, to_finalizer: to, spends: SPENT };
        assert_eq!(invalid(&unbonded, &[redelegate(other, address), publish.clone()]), Vec::<usize>::new(), "redelegated to it, then the certificate");

        let bonded = chain_with_bond(identity);
        assert_eq!(invalid(&bonded, &[publish.clone()]), Vec::<usize>::new(), "bonded by the chain");
        assert!(!check("after-redelegate-away", (false, false), &bonded, &[redelegate(address, other), publish.clone()]));
        let unbond = StakingAction::Unbond { unique_pubkey: KEY, signature: None, spends: SPENT };
        assert!(!check("after-unbond", (false, false), &bonded, &[unbond, publish]));

        // The identity's bank alone: no bond targets it. It has published hot key version 0,
        // which authorizes conversions, so the certificate is of version 1.
        const CONVERTED_KEY: BondKey = BondKey::from_blincs([0x73; BondKey::BLINCS_KEY_BYTES]);
        const BANK: u64 = 100;
        let hot_secret = |version| SecretKey::derive(NODE_HOT_KEY_SCHEME, &[0x72; 32], version).unwrap();
        let certificate = HotKeyCertificate::sign(chain_id, 1, hot_secret(1).public_key(), &cold, intent_commitment(&intent_secret)).unwrap();
        let publish = StakingAction::PublishHotKey(std::sync::Arc::new(certificate));
        let mut banked = Chain::new(
            &network,
            Height(CREATED),
            NoteCommitmentTrees::default(),
            Default::default(),
            ValueBalance::zero(),
            [(KEY, Bond::new(Amount::try_from(1000u64).unwrap(), other_id, loc(CREATED), SPENT), BondStatus::Active)],
            crate::service::staking_pool::ChainStakingPool::seeded(&network, [(KEY, Bond::new(Amount::try_from(1000u64).unwrap(), other_id, loc(CREATED), SPENT), BondStatus::Active)], [(identity, BANK)]),
            std::iter::empty(),
        );
        banked.hot_keys.insert(identity, PublishedHotKey { key_version: 0, hot_key: hot_secret(0).public_key() });
        let convert = |amount_zats: u64| StakingAction::ConvertFinalizerReward {
            unique_pubkey: CONVERTED_KEY, signature: None, bond_salt: BondSalt([0; 32]), tag: zcash_primitives::bft::BondTag([0; 32]), this_finalizer: identity,
            amount_zats,
            last_conversion: TxId::NULL,
            finalizer_signature: sign_finalizer_reward_conversion(&hot_secret(0), &chain_id, identity, &CONVERTED_KEY, amount_zats, TxId::NULL).unwrap(),
        };
        let redelegate_converted = StakingAction::Redelegate {
            unique_pubkey: CONVERTED_KEY, signature: None, from_finalizer: address, to_finalizer: other, spends: TxId::from(tx_hash(0)),
        };
        assert_eq!(invalid(&banked, &[publish.clone()]), Vec::<usize>::new(), "a non-empty bank, then the certificate");
        assert_eq!(invalid(&banked, &[convert(BANK), publish.clone()]), Vec::<usize>::new(), "the bank converted to a bond, then the certificate");
        assert!(check(
            "after-partial-conversion-redelegate", (false, true), &banked,
            &[convert(BANK / 10), redelegate_converted.clone(), publish.clone()],
        ));
        assert!(!check(
            "after-full-conversion-redelegate", (false, false), &banked,
            &[convert(BANK), redelegate_converted, publish],
        ));
    }
}
