//! Delegation bond validation for contextual checks.

use std::collections::{HashMap, HashSet};

use zcash_primitives::bft::{BondKey, PubKeyID};
use zcash_primitives::transaction::TxId;

use crate::{
    service::{
        finalized_state::{disk_format::DelegationBond, ZebraDb},
        non_finalized_state::Chain,
    },
    SemanticallyVerifiedBlock, ValidateContextError,
};

/// Validate all delegation bond operations in a [`SemanticallyVerifiedBlock`].
/// If any of the operations are invalid, return an error.
///
/// This function:
/// - Validates that CreateNewDelegationBond doesn't create duplicate bonds
/// - Validates that BeginDelegationUnbonding references existing active bonds created at least
///   the network's staking action delay earlier
/// - Validates that WithdrawDelegationBond references existing unbonding bonds unbonded at least
///   the network's staking action delay earlier, and from FeaturenetUpgrade4 (once a withdrawal
///   finality rule is selected) on a chain that has finalized far enough past the unbonding
/// - Validates that RetargetDelegationBond references existing active bonds
pub fn validate_delegation_bonds(
    semantically_verified: &SemanticallyVerifiedBlock,
    non_finalized_chain: &Chain,
    finalized_state: &ZebraDb,
) -> Result<(), ValidateContextError> {
    let mut in_block = InBlockBonds::default();
    for (index, (transaction, transaction_hash)) in semantically_verified.block.transactions.iter().zip(semantically_verified.transaction_hashes.iter()).enumerate() {
        if let Some(staking_action) = transaction.staking_action() {
            let result = in_block.apply(staking_action, *transaction_hash, semantically_verified.height, non_finalized_chain, finalized_state);
            network_trace::staking::record(|| {
                let block = semantically_verified;
                let header = &block.block.header;
                let tx = TxId::from(*transaction_hash);
                let a = staking_action;
                let key = blake3::hash(&a.bond_key().0);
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
/// ones [`validate_delegation_bonds`] applies, not a second copy that can drift from them.
pub fn invalid_staking_actions(
    staking_actions: &[(zcash_primitives::transaction::StakingAction, zebra_chain::transaction::Hash)],
    height: zebra_chain::block::Height,
    non_finalized_chain: &Chain,
    finalized_state: &ZebraDb,
) -> Vec<usize> {
    let mut in_block = InBlockBonds::default();
    let mut invalid = Vec::new();
    for (i, (staking_action, transaction_hash)) in staking_actions.iter().enumerate() {
        if in_block.apply(staking_action, *transaction_hash, height, non_finalized_chain, finalized_state).is_err() {
            invalid.push(i);
        }
    }
    invalid
}

/// What the staking actions earlier in a block have done, layered over the chain the block
/// extends. `apply` validates an action against it and then records the action, and leaves it
/// unchanged when the action is rejected.
#[derive(Default)]
struct InBlockBonds {
    new_bonds: HashMap<BondKey, DelegationBond>,
    // bonds that unbonded or withdrew earlier in the block; see `apply`
    unbonded_or_withdrawn: HashSet<BondKey>,
    // bond_key -> target after in-block retargets, so a second retarget in the
    // same block validates its `from` against the first one's `to`
    retargets: HashMap<BondKey, PubKeyID>,
    // finalizer -> bank balance after in-block conversions; the block's own
    // commission is paid after its transactions, so it never funds them
    banks: HashMap<PubKeyID, u64>,
    // bond_key -> bond txid after in-block creates and spends, so an action on a
    // bond created or spent earlier in the block must name that transaction
    bond_txids: HashMap<BondKey, TxId>,
    // the extended chain's finalized height, read at the block's first withdrawal
    chain_finalized_height: std::cell::OnceCell<Option<zebra_chain::block::Height>>,
    // identity -> hot key after in-block certificates, so a second certificate for one identity
    // in a block must be above the first, and a conversion after a certificate is authorized by
    // its key
    hot_keys: HashMap<PubKeyID, zcash_primitives::bft::hot_key::PublishedHotKey>,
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

/// The current txid of `bond`, which `chain` holds if it is given and the finalized state
/// holds otherwise: the txid of the last action that spent it, or of the transaction that
/// created it.
pub(crate) fn bond_txid(bond: &DelegationBond, chain: Option<&Chain>, finalized_state: &ZebraDb) -> TxId {
    bond.current_bond_txid(|created_at| {
        TxId::from(
            chain
                .and_then(|chain| chain.blocks.get(&created_at.height))
                .and_then(|block| block.transaction_hashes.get(created_at.index.as_usize()).copied())
                .or_else(|| finalized_state.transaction_hash(created_at))
                .expect("a bond's creating transaction is in the chain that holds the bond"),
        )
    })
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

/// Refuses a certificate of `key_version` for `identity` unless it supersedes `in_force`, the
/// version in force ([`zcash_primitives::bft::hot_key::supersedes`], D5). Blocks and templates
/// apply this through [`validate_delegation_bonds`] and [`invalid_staking_actions`], and the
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
/// through [`validate_delegation_bonds`] and [`invalid_staking_actions`], after the block's
/// earlier actions, and the mempool against the chain the next block extends ([`has_stake`]).
pub fn check_hot_key_staked(identity: PubKeyID, staked: bool) -> Result<(), ValidateContextError> {
    if staked {
        Ok(())
    } else {
        Err(ValidateContextError::UnstakedHotKeyCertificate { identity })
    }
}

/// Whether `identity` has stake on `chain`, which carries every bond and bank the finalized state
/// holds as well as its own: an active bond targets it or its bank is non-empty, as for
/// `Chain::staked_identities`.
pub fn has_stake(identity: &PubKeyID, chain: &Chain, finalized_state: &ZebraDb) -> bool {
    InBlockBonds::default().has_stake(identity, chain, finalized_state)
}

/// Refuses a reward conversion of `amount_zats` from `finalizer`'s bank into the bond `bond_key`
/// unless `signature` is the authorization ([`zcash_primitives::bft::verify_finalizer_reward_conversion`])
/// by `published`, the hot key `finalizer` last published as the chain the conversion's block
/// extends holds it (`None` when it has published none), on the chain whose genesis block hash is
/// `chain_id`. A hot key it has replaced, or any other key, authorizes nothing. Blocks and
/// templates apply this through [`validate_delegation_bonds`] and [`invalid_staking_actions`],
/// after the block's earlier certificates, and the mempool at the tip.
pub fn check_reward_conversion_authorized(
    chain_id: &[u8; 32],
    finalizer: PubKeyID,
    bond_key: &zcash_primitives::bft::BondKey,
    amount_zats: u64,
    signature: &zcash_primitives::bft::scheme::TaggedSignature,
    published: Option<&zcash_primitives::bft::hot_key::PublishedHotKey>,
) -> Result<(), ValidateContextError> {
    let Some(published) = published else {
        return Err(ValidateContextError::UnauthorizedRewardConversion { finalizer, reason: "it has published no hot key" });
    };
    if !zcash_primitives::bft::verify_finalizer_reward_conversion(&published.hot_key, chain_id, finalizer, bond_key, amount_zats, signature) {
        return Err(ValidateContextError::UnauthorizedRewardConversion {
            finalizer,
            reason: "the signature is not its current hot key's over this chain, bond key and amount",
        });
    }
    Ok(())
}

impl InBlockBonds {
    /// The hot key `identity` last published, after this block's earlier certificates.
    fn published_hot_key(
        &self,
        identity: &PubKeyID,
        non_finalized_chain: &Chain,
        finalized_state: &ZebraDb,
    ) -> Option<zcash_primitives::bft::hot_key::PublishedHotKey> {
        self.hot_keys.get(identity).cloned().or_else(|| published_hot_key(identity, Some(non_finalized_chain), finalized_state))
    }

    /// `finalizer`'s bank, after this block's earlier conversions.
    fn bank(&self, finalizer: &PubKeyID, non_finalized_chain: &Chain, finalized_state: &ZebraDb) -> u64 {
        // The chain's banks are seeded from the finalized state, so the chain alone is
        // authoritative for a fork; only a chain that is being created fresh could lack the key,
        // and then the db has it.
        self.banks.get(finalizer).copied().unwrap_or_else(|| {
            non_finalized_chain.finalizer_rewards.get(finalizer).copied().unwrap_or_else(|| finalized_state.finalizer_reward(finalizer))
        })
    }

    /// Whether `identity` has stake after this block's earlier actions: an active bond targets it
    /// or its bank is non-empty, as for `Chain::staked_identities`. A conversion that empties
    /// the bank makes a bond targeting the identity, which a later retarget or unbond in the
    /// block may take away.
    fn has_stake(&self, identity: &PubKeyID, non_finalized_chain: &Chain, finalized_state: &ZebraDb) -> bool {
        self.has_active_bond(identity, non_finalized_chain) || self.bank(identity, non_finalized_chain, finalized_state) != 0
    }

    /// Whether an active bond targets `identity`, after this block's earlier actions: one it
    /// created, or one of `non_finalized_chain`'s that it left active, each at its target after
    /// the block's retargets. The chain carries every bond the finalized state holds.
    fn has_active_bond(&self, identity: &PubKeyID, non_finalized_chain: &Chain) -> bool {
        let targets = |bond_key: &BondKey, target: PubKeyID| {
            !self.unbonded_or_withdrawn.contains(bond_key) && self.retargets.get(bond_key).copied().unwrap_or(target) == *identity
        };
        self.new_bonds.iter().any(|(bond_key, bond)| targets(bond_key, bond.target_finalizer))
            || non_finalized_chain.delegation_bonds.iter().any(|(bond_key, (bond, status))| {
                matches!(status, crate::service::non_finalized_state::BondStatusInChain::Active) && targets(bond_key, bond.target_finalizer)
            })
    }

    /// The bond txid an action on `bond_key` must spend, after this block's earlier actions,
    /// or `None` if there is no such bond.
    fn current_bond_txid(&self, bond_key: BondKey, non_finalized_chain: &Chain, finalized_state: &ZebraDb) -> Option<TxId> {
        if let Some(bond_txid) = self.bond_txids.get(&bond_key) {
            return Some(*bond_txid);
        }
        if let Some((bond, _status)) = non_finalized_chain.delegation_bonds.get(&bond_key) {
            return Some(bond_txid(bond, Some(non_finalized_chain), finalized_state));
        }
        finalized_state
            .delegation_bond(&bond_key)
            .map(|bond| bond_txid(&bond, Some(non_finalized_chain), finalized_state))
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
        use zebra_chain::parameters::NetworkUpgrade;

        // A certificate names no bond, so none of the bond rules below apply to it.
        if let Some(certificate) = staking_action.hot_key_certificate() {
            return self.apply_hot_key_certificate(certificate, non_finalized_chain, finalized_state);
        }

        let bond_key = staking_action.bond_key();

        // From FeaturenetUpgrade3 a bond is a single unspent output, and an action on it must
        // spend its current txid. Before, the spending form is refused, so a chain that never
        // activates the upgrade validates as it always has.
        let spends_bond_txids = NetworkUpgrade::FeaturenetUpgrade3
            .activation_height(&non_finalized_chain.network())
            .is_some_and(|activation_height| height >= activation_height);
        if staking_action.acts_on_existing_bond() {
            match (spends_bond_txids, staking_action.spends()) {
                (true, None) => {
                    return Err(ValidateContextError::InvalidDelegationBond(format!(
                        "from FeaturenetUpgrade3 an action on a bond must spend its txid: {:?}",
                        bond_key
                    )));
                }
                (false, Some(_)) => {
                    return Err(ValidateContextError::InvalidDelegationBond(format!(
                        "an action cannot spend a bond txid before FeaturenetUpgrade3: {:?}",
                        bond_key
                    )));
                }
                (true, Some(spends)) => match self.current_bond_txid(bond_key, non_finalized_chain, finalized_state) {
                    Some(current_bond_txid) if current_bond_txid == spends => {}
                    Some(current_bond_txid) => {
                        return Err(ValidateContextError::InvalidDelegationBond(format!(
                            "action spends bond txid {:?}, but the bond's current txid is {:?}: {:?}",
                            spends, current_bond_txid, bond_key
                        )));
                    }
                    None => {
                        return Err(ValidateContextError::InvalidDelegationBond(format!(
                            "action spends bond txid {:?} of a bond that does not exist: {:?}",
                            spends, bond_key
                        )));
                    }
                },
                (false, None) => {}
            }
        }

        // Once a bond unbonds or withdraws, no later action on it in the same block can be valid:
        // retarget and unbond need an active bond, withdrawal needs STAKING_ACTION_DELAY blocks
        // after the unbond, and the key already exists for a create. The per-kind checks below
        // read the chain, which doesn't show this block's earlier actions, so this is checked once
        // for every kind. Without it, retarget after unbond was accepted (STAKING_AUDIT S3), and a
        // second withdrawal of the same bond was accepted and then panicked the commit, which
        // expects every withdrawal to find its bond unbonding.
        if self.unbonded_or_withdrawn.contains(&bond_key) {
            return Err(ValidateContextError::InvalidDelegationBond(format!(
                "delegation bond already unbonded or withdrawn earlier in this block: {:?}",
                bond_key
            )));
        }

        // A finalizer address names an identity only when its work stamp passes on this chain:
        // the identity the stake belongs to is derived from `K` and `r`, and `r` comes only from
        // the cold seed, so stake can name an existing identity only through the address its
        // finalizer published. Retarget's `from_finalizer` must pass too.
        let chain_id = non_finalized_chain.network().genesis_hash().0;
        for address in [staking_action.target_finalizer_address(), staking_action.from_finalizer_address()].into_iter().flatten() {
            if address.checked_identity(&chain_id).is_none() {
                return Err(ValidateContextError::InvalidDelegationBond(format!(
                    "finalizer address whose work stamp fails on this chain: {:?}",
                    address
                )));
            }
        }

        // The transaction verifier checks this too, but against the height the transaction
        // entered the mempool at. A template built later, past the activation height, relies on
        // this one to leave the transaction out.
        if !staking_action.amount_is_valid_at(&non_finalized_chain.network(), height.0) {
            return Err(ValidateContextError::InvalidDelegationBond(format!(
                "bond amount {} is not a power of 10 zats: {:?}",
                staking_action.amount_zats(), bond_key
            )));
        }

        match staking_action.kind() {
            StakingActionKind::CreateNewDelegationBond => {
                // Check that bond doesn't already exist
                validate_create_new_bond(
                    bond_key,
                    &self.new_bonds,
                    non_finalized_chain,
                    finalized_state,
                )?;

                // Track this new bond for subsequent validation in this block
                let amount =
                    zebra_chain::amount::Amount::try_from(staking_action.amount_zats())
                        .map_err(|e| {
                            ValidateContextError::InvalidDelegationBond(format!(
                                "invalid bond amount: {:?}",
                                e
                            ))
                        })?;
                let target_finalizer = staking_action.target_finalizer(&chain_id);
                let bond = DelegationBond::new(
                    amount,
                    target_finalizer,
                    crate::service::finalized_state::disk_format::TransactionLocation::from_usize(
                        height,
                        0,
                    ),
                );
                self.new_bonds.insert(bond_key, bond);
                self.bond_txids.insert(bond_key, TxId::from(transaction_hash));
            }
            StakingActionKind::BeginDelegationUnbonding => {
                // Check that bond exists and is active
                validate_bond_for_unbonding(
                    bond_key,
                    height,
                    &self.new_bonds,
                    non_finalized_chain,
                    finalized_state,
                )?;

                self.unbonded_or_withdrawn.insert(bond_key);
            }
            StakingActionKind::WithdrawDelegationBond => {
                // From FeaturenetUpgrade4, once a rule is selected, a withdrawal also waits for the
                // chain the block extends to finalize past its unbonding, so it cannot happen while
                // finality is stalled. The extended chain, not the block, so the mempool's check at
                // the tip is exactly the next block's.
                let finality = zcash_primitives::bft::WITHDRAWAL_FINALITY
                    .filter(|_| {
                        NetworkUpgrade::FeaturenetUpgrade4
                            .activation_height(&non_finalized_chain.network())
                            .is_some_and(|activation_height| height >= activation_height)
                    })
                    .map(|rule| ChainFinality {
                        rule,
                        finalized_height: *self
                            .chain_finalized_height
                            .get_or_init(|| chain_finalized_height(Some(non_finalized_chain), finalized_state)),
                    });

                // Check that bond exists, is unbonding, and withdrawal amount matches bond amount
                validate_bond_for_withdrawal(
                    bond_key,
                    height,
                    staking_action.amount_zats(),
                    finality,
                    non_finalized_chain,
                )?;

                self.unbonded_or_withdrawn.insert(bond_key);
            }
            StakingActionKind::RetargetDelegationBond => {
                // Check that bond exists and is active
                validate_bond_for_retarget(
                    bond_key,
                    &self.new_bonds,
                    non_finalized_chain,
                    finalized_state,
                )?;

                // `from_finalizer` must name the bond's actual current
                // target (in-block retargets and creates included). This
                // keeps every bond's target derivable by replaying
                // transactions forward or backward.
                let from_pk = staking_action
                    .from_finalizer_address()
                    .expect("retarget carries from_finalizer")
                    .identity(&chain_id);
                let current_target = self.retargets
                    .get(&bond_key)
                    .copied()
                    .or_else(|| self.new_bonds.get(&bond_key).map(|b| b.target_finalizer))
                    .or_else(|| {
                        non_finalized_chain
                            .delegation_bonds
                            .get(&bond_key)
                            .map(|(b, _status)| b.target_finalizer)
                    })
                    .or_else(|| {
                        finalized_state
                            .delegation_bond(&bond_key)
                            .map(|b| b.target_finalizer)
                    })
                    .expect("bond exists: validate_bond_for_retarget passed");
                if from_pk != current_target {
                    return Err(ValidateContextError::InvalidDelegationBond(format!(
                        "retarget from_finalizer {} does not match bond's current target {}: {:?}",
                        from_pk, current_target, bond_key
                    )));
                }
                self.retargets.insert(bond_key, staking_action.target_finalizer(&chain_id));
            }
            StakingActionKind::ConvertFinalizerRewardToDelegationBond => {
                // The finalizer's current hot key authorized it, the new bond key is fresh, and
                // the bank covers it.
                if let zcash_primitives::transaction::StakingAction::ConvertFinalizerRewardToDelegationBond {
                    this_finalizer, amount_zats, finalizer_signature, ..
                } = staking_action
                {
                    let published = self.published_hot_key(this_finalizer, non_finalized_chain, finalized_state);
                    check_reward_conversion_authorized(
                        &non_finalized_chain.network().genesis_hash().0,
                        *this_finalizer,
                        &bond_key,
                        *amount_zats,
                        finalizer_signature,
                        published.as_ref(),
                    )?;
                }
                validate_create_new_bond(
                    bond_key,
                    &self.new_bonds,
                    non_finalized_chain,
                    finalized_state,
                )?;

                let amount_zats = staking_action.amount_zats();
                if amount_zats == 0 {
                    return Err(ValidateContextError::InvalidDelegationBond(format!(
                        "finalizer reward conversion of zero zats: {:?}",
                        bond_key
                    )));
                }
                let finalizer = staking_action.target_finalizer(&chain_id);
                let bank = self.bank(&finalizer, non_finalized_chain, finalized_state);
                if bank < amount_zats {
                    return Err(ValidateContextError::InvalidDelegationBond(format!(
                        "finalizer {} reward bank {} cannot cover conversion of {}: {:?}",
                        finalizer, bank, amount_zats, bond_key
                    )));
                }
                let amount = zebra_chain::amount::Amount::try_from(amount_zats)
                    .map_err(|e| ValidateContextError::InvalidDelegationBond(format!("invalid bond amount: {:?}", e)))?;
                self.banks.insert(finalizer, bank - amount_zats);
                let bond = DelegationBond::new(
                    amount,
                    finalizer,
                    crate::service::finalized_state::disk_format::TransactionLocation::from_usize(
                        height,
                        0,
                    ),
                );
                self.new_bonds.insert(bond_key, bond);
                self.bond_txids.insert(bond_key, TxId::from(transaction_hash));
            }
            StakingActionKind::Null => {}
            StakingActionKind::PublishHotKey => unreachable!("a certificate returned above"),
        }

        if staking_action.spends().is_some() {
            self.bond_txids.insert(bond_key, TxId::from(transaction_hash));
        }

        Ok(())
    }
}

/// Validates CreateNewDelegationBond: ensures the bond key doesn't already exist.
fn validate_create_new_bond(
    bond_key: BondKey,
    block_new_bonds: &HashMap<BondKey, DelegationBond>,
    non_finalized_chain: &Chain,
    finalized_state: &ZebraDb,
) -> Result<(), ValidateContextError> {
    // Check if bond was already created in this block
    if block_new_bonds.contains_key(&bond_key) {
        return Err(ValidateContextError::InvalidDelegationBond(format!(
            "duplicate delegation bond in block: {:?}",
            bond_key
        )));
    }

    // Check if bond exists in non-finalized state (in any status)
    if non_finalized_chain.delegation_bonds.contains_key(&bond_key) {
        return Err(ValidateContextError::InvalidDelegationBond(format!(
            "delegation bond already exists: {:?}",
            bond_key
        )));
    }

    // Check if bond exists in finalized state
    if finalized_state.delegation_bond(&bond_key).is_some() {
        return Err(ValidateContextError::InvalidDelegationBond(format!(
            "delegation bond already exists in finalized state: {:?}",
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
        return Err(ValidateContextError::InvalidDelegationBond(format!(
            "staking action delay not met: last action at height {}, this one at {}, {} blocks required: {:?}",
            last_action.0, height.0, action_delay, bond_key
        )));
    }
    Ok(())
}

/// Validates BeginDelegationUnbonding: ensures the bond exists, is active, and was created at least
/// the network's staking action delay before `height`.
fn validate_bond_for_unbonding(
    bond_key: BondKey,
    height: zebra_chain::block::Height,
    block_new_bonds: &HashMap<BondKey, DelegationBond>,
    non_finalized_chain: &Chain,
    finalized_state: &ZebraDb,
) -> Result<(), ValidateContextError> {
    if block_new_bonds.contains_key(&bond_key) {
        return validate_staking_action_delay(bond_key, height, height, non_finalized_chain);
    }

    // Check if bond exists in non-finalized state
    if let Some((bond, status)) = non_finalized_chain.delegation_bonds.get(&bond_key) {
        use crate::service::non_finalized_state::BondStatusInChain;

        match status {
            BondStatusInChain::Active => {
                return validate_staking_action_delay(bond_key, height, bond.created_at.height, non_finalized_chain);
            }
            BondStatusInChain::Unbonding { .. } => {
                return Err(ValidateContextError::InvalidDelegationBond(format!(
                    "delegation bond is already unbonding: {:?}",
                    bond_key
                )));
            }
            BondStatusInChain::Withdrawn { .. } => {
                return Err(ValidateContextError::InvalidDelegationBond(format!(
                    "delegation bond is already withdrawn: {:?}",
                    bond_key
                )));
            }
            BondStatusInChain::Burned => {
                return Err(ValidateContextError::InvalidDelegationBond(format!(
                    "delegation bond is burned: {:?}",
                    bond_key
                )));
            }
        }
    }

    // Check finalized state - bond must exist and be active
    if let Some(bond) = finalized_state.delegation_bond(&bond_key) {
        if finalized_state.is_bond_active(&bond_key) {
            return validate_staking_action_delay(bond_key, height, bond.created_at.height, non_finalized_chain);
        } else {
            return Err(ValidateContextError::InvalidDelegationBond(format!(
                "delegation bond is not active: {:?}",
                bond_key
            )));
        }
    }

    // Bond not found anywhere
    Err(ValidateContextError::InvalidDelegationBond(format!(
        "delegation bond not found: {:?}",
        bond_key
    )))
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
        _ => Err(ValidateContextError::InvalidDelegationBond(format!(
            "withdrawal waits for finality: unbonded at height {}, the chain has finalized {:?}, and must finalize {} ({:?}): {:?}",
            unbonded_at.0, finalized_height.map(|height| height.0), required.0, rule, bond_key
        ))),
    }
}

/// Validates WithdrawDelegationBond: ensures the bond exists, is unbonding, was unbonded at least
/// the network's staking action delay before `height`, and the amount matches. With `finality`
/// given (from FeaturenetUpgrade4, once a rule is selected), the chain must also have finalized
/// far enough past the unbonding; see [`validate_withdrawal_finality`].
fn validate_bond_for_withdrawal(
    bond_key: BondKey,
    height: zebra_chain::block::Height,
    withdrawal_amount: u64,
    finality: Option<ChainFinality>,
    non_finalized_chain: &Chain,
) -> Result<(), ValidateContextError> {
    // Check if bond exists in non-finalized state
    if let Some((bond, status)) = non_finalized_chain.delegation_bonds.get(&bond_key) {
        use crate::service::non_finalized_state::BondStatusInChain;

        match status {
            BondStatusInChain::Unbonding { unbonded_at } => {
                // Validate that withdrawal amount matches bond amount
                let bond_amount: u64 = bond.amount.into();
                if withdrawal_amount != bond_amount {
                    return Err(ValidateContextError::InvalidDelegationBond(format!(
                        "withdrawal amount {} does not match bond amount {}: {:?}",
                        withdrawal_amount, bond_amount, bond_key
                    )));
                }
                validate_staking_action_delay(bond_key, height, unbonded_at.height, non_finalized_chain)?;
                if let Some(finality) = finality {
                    validate_withdrawal_finality(bond_key, unbonded_at.height, finality, non_finalized_chain)?;
                }
                return Ok(());
            }
            BondStatusInChain::Active => {
                return Err(ValidateContextError::InvalidDelegationBond(format!(
                    "delegation bond must be unbonded before withdrawal: {:?}",
                    bond_key
                )));
            }
            BondStatusInChain::Withdrawn { .. } => {
                return Err(ValidateContextError::InvalidDelegationBond(format!(
                    "delegation bond is already withdrawn: {:?}",
                    bond_key
                )));
            }
            BondStatusInChain::Burned => {
                return Err(ValidateContextError::InvalidDelegationBond(format!(
                    "delegation bond is burned: {:?}",
                    bond_key
                )));
            }
        }
    }

    // Bond not found in non-finalized state
    Err(ValidateContextError::InvalidDelegationBond(format!(
        "delegation bond not found: {:?}",
        bond_key
    )))
}

/// Validates RetargetDelegationBond: ensures the bond exists and is active.
fn validate_bond_for_retarget(
    bond_key: BondKey,
    block_new_bonds: &HashMap<BondKey, DelegationBond>,
    non_finalized_chain: &Chain,
    finalized_state: &ZebraDb,
) -> Result<(), ValidateContextError> {
    // Check if bond was created in this block (allowed to retarget immediately)
    if block_new_bonds.contains_key(&bond_key) {
        return Ok(());
    }

    // Check if bond exists in non-finalized state
    if let Some((_bond, status)) = non_finalized_chain.delegation_bonds.get(&bond_key) {
        use crate::service::non_finalized_state::BondStatusInChain;

        match status {
            BondStatusInChain::Active => return Ok(()),
            BondStatusInChain::Unbonding { .. } => {
                return Err(ValidateContextError::InvalidDelegationBond(format!(
                    "cannot retarget unbonding delegation bond: {:?}",
                    bond_key
                )));
            }
            BondStatusInChain::Withdrawn { .. } => {
                return Err(ValidateContextError::InvalidDelegationBond(format!(
                    "cannot retarget withdrawn delegation bond: {:?}",
                    bond_key
                )));
            }
            BondStatusInChain::Burned => {
                return Err(ValidateContextError::InvalidDelegationBond(format!(
                    "cannot retarget burned delegation bond: {:?}",
                    bond_key
                )));
            }
        }
    }

    // Check finalized state - bond must exist and be active
    if finalized_state.delegation_bond(&bond_key).is_some() {
        if finalized_state.is_bond_active(&bond_key) {
            return Ok(());
        } else {
            return Err(ValidateContextError::InvalidDelegationBond(format!(
                "cannot retarget delegation bond that is not active: {:?}",
                bond_key
            )));
        }
    }

    // Bond not found anywhere
    Err(ValidateContextError::InvalidDelegationBond(format!(
        "delegation bond not found for retarget: {:?}",
        bond_key
    )))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use zcash_primitives::bft::FinalizerAddress;
    use zcash_primitives::transaction::STAKING_ACTION_DELAY;
    use zebra_chain::{
        amount::Amount, block::Height, parallel::tree::NoteCommitmentTrees, parameters::Network,
        value_balance::ValueBalance,
    };

    use super::*;
    use crate::{
        service::finalized_state::{
            disk_format::{BondStatus, TransactionLocation},
            FinalizedState,
        },
        Config,
    };
    use zcash_primitives::bft::{BondSalt, BondSignature};

    const KEY: BondKey = BondKey([1; 32]);
    const CREATED: u32 = 100;

    fn loc(height: u32) -> TransactionLocation {
        TransactionLocation::from_usize(Height(height), 1)
    }

    fn bond() -> DelegationBond {
        DelegationBond::new(Amount::try_from(1000u64).unwrap(), PubKeyID([7; 32]), loc(CREATED))
    }

    fn chain_with(status: BondStatus) -> Chain {
        Chain::new(
            &Network::Mainnet,
            Height(CREATED),
            NoteCommitmentTrees::default(),
            Default::default(),
            ValueBalance::zero(),
            [(KEY, bond(), status)],
            std::iter::empty(),
            std::iter::empty(),
        )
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

    /// A finalizer address of `network` whose stamp passes, ground for `K` = `seed` x 32, and the
    /// identity it names there.
    fn address_on(network: &Network, seed: u8) -> (FinalizerAddress, PubKeyID) {
        let chain_id = network.genesis_hash().0;
        let (_, intent_secret) = zcash_primitives::bft::identity::grind_intent_secret(&[seed; 32], &chain_id, &[seed; 32]);
        let address = FinalizerAddress { cold_key_hash: [seed; 32], intent_secret };
        (address, address.identity(&chain_id))
    }

    /// From FeaturenetUpgrade3 a retarget must spend the bond's current txid: the txid of the
    /// transaction that created the bond, then of the last action that spent it, and never the
    /// bond key. So a retarget can't be mined twice, even after the bond is moved back to where it
    /// started. Before the upgrade the spending form is refused and the old one accepted.
    #[test]
    fn bond_actions_spend_the_bond_txid_from_featurenet_upgrade_3() {
        use zcash_primitives::transaction::StakingAction;
        use zebra_chain::parameters::testnet::{ConfiguredActivationHeights, RegtestParameters};

        const ACTIVATION: u32 = CREATED + 50;
        const NEW_KEY: BondKey = BondKey([0x20; 32]);
        let network = Network::new_regtest(RegtestParameters::from(ConfiguredActivationHeights {
            featurenet_upgrade_3: Some(ACTIVATION),
            ..Default::default()
        }));
        let (a, a_id) = address_on(&network, 1);
        let (b, b_id) = address_on(&network, 2);
        // Spent once already, so its txid is known without the transaction that created it,
        // which this test's chain doesn't hold.
        let spent = TxId::from(tx_hash(9));
        let bond = DelegationBond {
            bond_txid: Some(spent),
            ..DelegationBond::new(Amount::try_from(1000u64).unwrap(), a_id, loc(CREATED))
        };
        let mut chain = Chain::new(
            &network,
            Height(CREATED),
            NoteCommitmentTrees::default(),
            Default::default(),
            ValueBalance::zero(),
            [(KEY, bond, BondStatus::Active)],
            std::iter::empty(),
            std::iter::empty(),
        );
        let finalized_state = finalized_state();
        let db = &finalized_state.db;
        let retarget_of = |key, from: FinalizerAddress, to: FinalizerAddress, spends| StakingAction::RetargetDelegationBond {
            unique_pubkey: key, signature: BondSignature::NIL, from_finalizer: from, to_finalizer: to, spends,
        };
        let retarget = |from, to, spends| retarget_of(KEY, from, to, spends);

        let below = Height(ACTIVATION - 1);
        assert_eq!(invalid_in_order(&[retarget(a, b, None)], below, &chain, db), Vec::<usize>::new());
        assert_eq!(invalid_in_order(&[retarget(a, b, Some(spent))], below, &chain, db), vec![0]);

        let at = Height(ACTIVATION);
        assert_eq!(invalid_in_order(&[retarget(a, b, None)], at, &chain, db), vec![0]);
        assert_eq!(invalid_in_order(&[retarget(a, b, Some(TxId::from_bytes([9; 32])))], at, &chain, db), vec![0]);
        assert_eq!(invalid_in_order(&[retarget(a, b, Some(TxId::from_bytes(KEY.0)))], at, &chain, db), vec![0]);
        assert_eq!(invalid_in_order(&[retarget(a, b, Some(spent))], at, &chain, db), Vec::<usize>::new());
        assert_eq!(invalid_in_order(&[retarget_of(NEW_KEY, a, b, Some(TxId::from_bytes(NEW_KEY.0)))], at, &chain, db), vec![0]);

        // A bond created earlier in the block starts at the create's txid, not at its key.
        let create = StakingAction::CreateNewDelegationBond {
            amount_zats: 1000, unique_pubkey: NEW_KEY, bond_salt: BondSalt([0; 32]), target_finalizer: a, signature: BondSignature::NIL,
        };
        assert_eq!(invalid_in_order(&[create.clone(), retarget_of(NEW_KEY, a, b, Some(TxId::from_bytes(NEW_KEY.0)))], at, &chain, db), vec![1]);
        assert_eq!(invalid_in_order(&[create.clone(), retarget_of(NEW_KEY, a, b, Some(TxId::from(tx_hash(0))))], at, &chain, db), Vec::<usize>::new());

        // In one block: there and back, each spending the last, and then the first one again.
        let there = retarget(a, b, Some(spent));
        let back = retarget(b, a, Some(TxId::from(tx_hash(0))));
        assert_eq!(invalid_in_order(&[there.clone(), back, there.clone()], at, &chain, db), vec![2]);

        // Across blocks: once mined, the bond's txid is the retarget's txid, so the same
        // retarget is refused after the bond is moved back.
        let mut mine = |target: PubKeyID, i| {
            let (bond, _status) = chain.delegation_bonds.get_mut(&KEY).unwrap();
            bond.target_finalizer = target;
            bond.bond_txid = Some(TxId::from(tx_hash(i)));
        };
        mine(b_id, 0);
        mine(a_id, 1);
        assert_eq!(bond_txid(&chain.delegation_bonds[&KEY].0, Some(&chain), db), TxId::from(tx_hash(1)));
        assert_eq!(invalid_in_order(&[there.clone()], Height(ACTIVATION + 2), &chain, db), vec![0]);
        assert_eq!(invalid_in_order(&[retarget(a, b, Some(TxId::from(tx_hash(1))))], Height(ACTIVATION + 2), &chain, db), Vec::<usize>::new());
    }

    /// A bond's txid is stored after the rest of the bond only once an action has spent it,
    /// so a record written before bond txids existed reads back as an unspent bond, whose txid
    /// is the txid of the transaction at its creation location.
    #[test]
    fn bond_txid_round_trips_through_disk_format() {
        use crate::service::finalized_state::{FromDisk, IntoDisk};

        let unspent = bond();
        assert_eq!(unspent.as_bytes().len(), 45);
        assert_eq!(DelegationBond::from_bytes(unspent.as_bytes()), unspent);

        let spent = DelegationBond { bond_txid: Some(TxId::from_bytes([5; 32])), ..bond() };
        assert_eq!(DelegationBond::from_bytes(spent.as_bytes()), spent);
        assert_eq!(spent.current_bond_txid(|_| panic!("a spent bond's txid is stored")), TxId::from_bytes([5; 32]));
        assert_eq!(
            unspent.current_bond_txid(|created_at| {
                assert_eq!(created_at, loc(CREATED));
                TxId::from_bytes([6; 32])
            }),
            TxId::from_bytes([6; 32])
        );
    }

    #[test]
    fn unbonding_waits_for_the_delay_after_creation() {
        let finalized_state = finalized_state();
        let chain = chain_with(BondStatus::Active);
        let unbond_at = |height| {
            validate_bond_for_unbonding(KEY, Height(height), &HashMap::new(), &chain, &finalized_state.db)
        };

        assert!(unbond_at(CREATED + STAKING_ACTION_DELAY - 1).is_err());
        assert!(unbond_at(CREATED + STAKING_ACTION_DELAY).is_ok());
    }

    #[test]
    fn unbonding_a_bond_created_in_the_same_block_is_rejected() {
        let finalized_state = finalized_state();
        let chain = chain_with(BondStatus::Active);
        let block_new_bonds = HashMap::from([(BondKey([2; 32]), bond())]);

        assert!(validate_bond_for_unbonding(BondKey([2; 32]), Height(500), &block_new_bonds, &chain, &finalized_state.db).is_err());
    }

    #[test]
    fn withdrawal_waits_for_the_delay_after_unbonding() {
        let unbonded = CREATED + 400;
        let chain = chain_with(BondStatus::Unbonding { unbonded_at: loc(unbonded) });
        let withdraw_at = |height| validate_bond_for_withdrawal(KEY, Height(height), 1000, None, &chain);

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
        let unbond = |key| StakingAction::BeginDelegationUnbonding { unique_pubkey: key, signature: BondSignature::NIL, spends: None };
        let height = Height(CREATED + STAKING_ACTION_DELAY);

        // An unknown bond, then a valid unbond, then the same bond unbonding a second time.
        let actions = [unbond(BondKey([9; 32])), unbond(KEY), unbond(KEY)];
        assert_eq!(invalid_in_order(&actions, height, &chain, &finalized_state.db), vec![0, 2]);

        // The staking action delay applies here too.
        let early = Height(CREATED + STAKING_ACTION_DELAY - 1);
        assert_eq!(invalid_in_order(&[unbond(KEY)], early, &chain, &finalized_state.db), vec![0]);
    }

    /// STAKING_AUDIT S3: a retarget that is valid on its own is rejected after the same bond
    /// unbonds earlier in the block, because an unbonding bond keeps its target.
    #[test]
    fn retarget_after_unbonding_in_the_same_block_is_rejected() {
        use zcash_primitives::transaction::StakingAction;

        let (from, from_id) = address_on(&Network::Mainnet, 1);
        let (to, _) = address_on(&Network::Mainnet, 2);
        let bond = DelegationBond::new(Amount::try_from(1000u64).unwrap(), from_id, loc(CREATED));
        let chain = Chain::new(
            &Network::Mainnet,
            Height(CREATED),
            NoteCommitmentTrees::default(),
            Default::default(),
            ValueBalance::zero(),
            [(KEY, bond, BondStatus::Active)],
            std::iter::empty(),
            std::iter::empty(),
        );
        let finalized_state = finalized_state();
        let height = Height(CREATED + STAKING_ACTION_DELAY);

        let retarget = StakingAction::RetargetDelegationBond { unique_pubkey: KEY, signature: BondSignature::NIL, from_finalizer: from, to_finalizer: to, spends: None };
        let unbond = StakingAction::BeginDelegationUnbonding { unique_pubkey: KEY, signature: BondSignature::NIL, spends: None };

        assert_eq!(invalid_in_order(&[retarget.clone()], height, &chain, &finalized_state.db), Vec::<usize>::new());
        assert_eq!(invalid_in_order(&[unbond, retarget], height, &chain, &finalized_state.db), vec![1]);
    }

    /// From the rule's activation height on, a new bond must be a power of 10 zats.
    #[test]
    fn new_bond_amount_must_be_a_power_of_10_once_active() {
        use zcash_primitives::transaction::{is_power_of_10, StakingAction};
        use zcash_protocol::consensus::{NetworkUpgrade, Parameters};

        for (n, expected) in [(0, false), (1, true), (10, true), (11, false), (20, false), (1000, true), (10u64.pow(19), true), (u64::MAX, false)] {
            assert_eq!(is_power_of_10(n), expected, "{n}");
        }

        let network = Network::new_default_testnet();
        let ACTIVATION = u32::from(network.activation_height(NetworkUpgrade::FeaturenetUpgrade1).unwrap());
        let finalized_state = finalized_state();
        let chain = Chain::new(
            &network,
            Height(CREATED),
            NoteCommitmentTrees::default(),
            Default::default(),
            ValueBalance::zero(),
            [(KEY, bond(), BondStatus::Active)],
            std::iter::empty(),
            std::iter::empty(),
        );
        let (target_finalizer, _) = address_on(&network, 1);
        let create = |amount_zats| StakingAction::CreateNewDelegationBond {
            amount_zats, unique_pubkey: BondKey([2; 32]), bond_salt: BondSalt([0; 32]), target_finalizer, signature: BondSignature::NIL,
        };
        let invalid_at = |height, amount_zats| {
            invalid_in_order(&[create(amount_zats)], Height(height), &chain, &finalized_state.db)
        };

        assert_eq!(invalid_at(ACTIVATION - 1, 1500), Vec::<usize>::new());
        assert_eq!(invalid_at(ACTIVATION, 1500), vec![0]);
        assert_eq!(invalid_at(ACTIVATION, 1000), Vec::<usize>::new());

        // Only a new bond is restricted: a conversion takes whatever the bank holds.
        let convert = StakingAction::ConvertFinalizerRewardToDelegationBond {
            unique_pubkey: BondKey([3; 32]), signature: BondSignature::NIL, bond_salt: BondSalt([0; 32]), this_finalizer: PubKeyID([4; 32]),
            amount_zats: 1500, finalizer_signature: zcash_primitives::bft::scheme::TaggedSignature::ed25519([0; 64]),
        };
        assert!(convert.amount_is_valid_at(&network, ACTIVATION));
    }

    /// A bond, or a retarget from or to an address, whose finalizer address fails its work stamp
    /// on the chain is refused; the same address with its ground `r` passes, and the bond belongs
    /// to the identity the address names.
    #[test]
    fn a_finalizer_address_whose_stamp_fails_is_refused() {
        use zcash_primitives::transaction::StakingAction;
        use zebra_chain::parameters::testnet::{ConfiguredActivationHeights, RegtestParameters};

        // FeaturenetUpgrade3 is pinned, so that a retarget spends the bond's txid whatever the
        // build's default schedule.
        let network = Network::new_regtest(RegtestParameters::from(ConfiguredActivationHeights {
            featurenet_upgrade_3: Some(CREATED),
            ..Default::default()
        }));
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
            std::iter::empty(),
            std::iter::empty(),
        );
        let create = |target_finalizer| StakingAction::CreateNewDelegationBond {
            amount_zats: 1000, unique_pubkey: BondKey([2; 32]), bond_salt: BondSalt([0; 32]), target_finalizer, signature: BondSignature::NIL,
        };
        let height = Height(CREATED + STAKING_ACTION_DELAY);
        let invalid = |action| invalid_in_order(&[action], height, &chain, &finalized_state.db);
        assert_eq!(invalid(create(failing)), vec![0]);
        assert_eq!(invalid(create(elsewhere)), vec![0]);
        assert_eq!(invalid(create(honest)), Vec::<usize>::new());
        assert_eq!(create(honest).target_finalizer(&network.genesis_hash().0), honest_id);

        let mut retarget_chain = chain.clone();
        let spent = TxId::from(tx_hash(9));
        let retargeted = &mut retarget_chain.delegation_bonds.get_mut(&KEY).unwrap().0;
        retargeted.target_finalizer = honest_id;
        retargeted.bond_txid = Some(spent);
        let retarget = |from_finalizer, to_finalizer| StakingAction::RetargetDelegationBond {
            unique_pubkey: KEY, signature: BondSignature::NIL, from_finalizer, to_finalizer, spends: Some(spent),
        };
        let invalid_retarget = |action| invalid_in_order(&[action], height, &retarget_chain, &finalized_state.db);
        assert_eq!(invalid_retarget(retarget(honest, failing)), vec![0]);
        assert_eq!(invalid_retarget(retarget(failing, honest)), vec![0]);
        assert_eq!(invalid_retarget(retarget(honest, honest)), Vec::<usize>::new());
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

        let withdraw = StakingAction::WithdrawDelegationBond { amount_zats: 1000, unique_pubkey: KEY, signature: BondSignature::NIL, spends: None };
        assert_eq!(invalid_in_order(&[withdraw.clone(), withdraw], height, &chain, &finalized_state.db), vec![1]);
    }

    /// A slashfork's activation empties each slashed finalizer's reward bank along with burning
    /// the bonds on it (#297). The burn leaves pool totals unchanged. Later commission
    /// funds a conversion under the ordinary balance rules.
    #[test]
    fn slash_activation_empties_the_slashed_finalizers_bank() {
        use crate::service::finalized_state::zebra_db::delegation::aggregate_stakes;
        use crate::service::non_finalized_state::BondStatusInChain;
        use zcash_primitives::bft::{hot_key::PublishedHotKey, scheme::{Scheme, SecretKey}, sign_finalizer_reward_conversion};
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
            [(SLASHED, 1500), (OTHER, 500)],
            std::iter::empty(),
        );
        // Each finalizer's current hot key authorizes its conversions.
        let hot = |finalizer: PubKeyID| SecretKey::derive(Scheme::MlDsa44Ed25519, &finalizer.0, 0).unwrap();
        for finalizer in [SLASHED, OTHER] {
            chain.hot_keys.insert(finalizer, PublishedHotKey { key_version: 0, hot_key: hot(finalizer).public_key() });
        }
        let chain_id = Network::Mainnet.genesis_hash().0;
        let convert = |finalizer| StakingAction::ConvertFinalizerRewardToDelegationBond {
            unique_pubkey: BondKey([3; 32]), signature: BondSignature::NIL, bond_salt: BondSalt([0; 32]), this_finalizer: finalizer,
            amount_zats: 100,
            finalizer_signature: sign_finalizer_reward_conversion(&hot(finalizer), &chain_id, finalizer, &BondKey([3; 32]), 100).unwrap(),
        };
        let height = Height(CREATED + 1);
        let stakes = |chain: &Chain| {
            let mut stakes = aggregate_stakes(
                chain.delegation_bonds.values().filter(|(_, status)| matches!(status, BondStatusInChain::Active)).map(|(bond, _)| (bond.target_finalizer, u64::from(bond.amount))),
                chain.finalizer_rewards.iter().map(|(finalizer, bank)| (*finalizer, *bank)),
            );
            stakes.sort();
            stakes
        };

        // Before the slash the bank funds a conversion and counts as stake.
        assert_eq!(invalid_in_order(&[convert(SLASHED)], height, &chain, &finalized_state.db), Vec::<usize>::new());
        assert_eq!(stakes(&chain), vec![(SLASHED, 2500), (OTHER, 500)]);

        // An activation at height 1 has an empty slash window, so the burn reads no blocks.
        let reverts = chain.apply_slash_burns(&finalized_state.db, &[SLASHED], Height(1));
        assert_eq!(reverts.bonds, vec![(KEY, BondStatusInChain::Active)]);
        assert_eq!(reverts.banks, vec![(SLASHED, 1500)]);

        // The bank is zero, not missing, so the finalized balance can't show through it.
        assert_eq!(chain.finalizer_rewards.get(&SLASHED), Some(&0));
        assert_eq!(chain.finalizer_rewards.get(&OTHER), Some(&500));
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
            chain.finalizer_rewards.insert(key, 99);
            assert_eq!(invalid_in_order(&[convert(key)], height, &chain, &finalized_state.db), vec![0]);
            chain.finalizer_rewards.insert(key, 100);
            assert!(invalid_in_order(&[convert(key)], height, &chain, &finalized_state.db).is_empty());
        }
    }

    /// A certificate is taken only while its identity has stake: an active bond targeting it, or a
    /// non-empty bank. Not with no bond, one targeting another identity or one unbonding, while
    /// its bank is empty or absent.
    #[test]
    fn a_hot_key_certificate_needs_stake_in_its_identity() {
        use zcash_primitives::bft::{
            hot_key::HotKeyCertificate,
            identity::{cold_key_hash, identity_of},
            scheme::{ColdSecretKey, Scheme, SecretKey},
        };
        use zcash_primitives::transaction::StakingAction;

        // Any intent commitment names an identity; this test checks no stamp.
        const INTENT_COMMITMENT: [u8; 32] = [0x53; 32];
        let cold = ColdSecretKey::from_cold_seed(&[0x50; 32]);
        let chain_id = Network::Mainnet.genesis_hash().0;
        let identity = PubKeyID(identity_of(&chain_id, &cold_key_hash(&cold.public_key()), &INTENT_COMMITMENT));
        let salt = std::env::temp_dir().join("zebra-state-test-blincs.salt");
        let hot = SecretKey::derive(Scheme::MlDsa44Ed25519, &[0x51; 32], 0).unwrap().public_key();
        let certificate = HotKeyCertificate::sign(chain_id, 0, hot, &cold, INTENT_COMMITMENT, &salt).unwrap();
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
                [(KEY, DelegationBond::new(Amount::try_from(1000u64).unwrap(), target, loc(CREATED)), status)],
                bank.map(|bank| (identity, bank)),
                std::iter::empty(),
            )
        };
        let chain_with_bond = |target: PubKeyID, status: BondStatus| chain_with_bond_and_bank(target, status, None);
        let refusal = |chain: &Chain| InBlockBonds::default().apply(&publish, tx_hash(0), height, chain, &finalized_state.db).err();
        let staked = |chain: &Chain| has_stake(&identity, chain, &finalized_state.db);

        let unbonded = chain_with_bond(PubKeyID([7; 32]), BondStatus::Active);
        assert!(!staked(&unbonded));
        assert!(
            matches!(refusal(&unbonded), Some(ValidateContextError::UnstakedHotKeyCertificate { identity: refused }) if refused == identity),
            "a bond targeting another identity: {:?}", refusal(&unbonded),
        );
        assert!(refusal(&chain_with(BondStatus::Active)).is_some(), "no bond targeting it");
        assert_eq!(invalid_in_order(std::slice::from_ref(&publish), height, &unbonded, &finalized_state.db), vec![0]);

        let unbonding = chain_with_bond(identity, BondStatus::Unbonding { unbonded_at: loc(CREATED) });
        assert!(!staked(&unbonding));
        assert!(refusal(&unbonding).is_some(), "a bond that is unbonding");

        let empty_bank = chain_with_bond_and_bank(PubKeyID([7; 32]), BondStatus::Active, Some(0));
        assert!(!staked(&empty_bank));
        assert!(refusal(&empty_bank).is_some(), "an empty bank");

        let bonded = chain_with_bond(identity, BondStatus::Active);
        assert!(staked(&bonded));
        assert_eq!(refusal(&bonded).map(|err| err.to_string()), None, "an active bond");
        assert_eq!(invalid_in_order(std::slice::from_ref(&publish), height, &bonded, &finalized_state.db), Vec::<usize>::new());

        let banked = chain_with_bond_and_bank(identity, BondStatus::Unbonding { unbonded_at: loc(CREATED) }, Some(1));
        assert!(staked(&banked));
        assert_eq!(refusal(&banked).map(|err| err.to_string()), None, "a non-empty bank and no active bond");
        assert_eq!(invalid_in_order(std::slice::from_ref(&publish), height, &banked, &finalized_state.db), Vec::<usize>::new());
    }

    /// A chain holds no hot key for an identity it has not staked; a certificate for one is held to
    /// the version the finalized state has in force.
    #[test]
    fn a_hot_key_version_the_chain_does_not_hold_is_read_from_the_finalized_state() {
        use zcash_primitives::bft::{
            hot_key::{HotKeyCertificate, PublishedHotKey},
            identity::{cold_key_hash, identity_of},
            scheme::{ColdSecretKey, Scheme, SecretKey},
        };
        use zcash_primitives::transaction::StakingAction;

        const INTENT_COMMITMENT: [u8; 32] = [0x63; 32];
        let cold = ColdSecretKey::from_cold_seed(&[0x60; 32]);
        let chain_id = Network::Mainnet.genesis_hash().0;
        let identity = PubKeyID(identity_of(&chain_id, &cold_key_hash(&cold.public_key()), &INTENT_COMMITMENT));
        let hot = |version| SecretKey::derive(Scheme::MlDsa44Ed25519, &[0x61; 32], version).unwrap().public_key();
        let salt = std::env::temp_dir().join("zebra-state-test-blincs.salt");
        let publish = |version: u64| {
            let certificate = HotKeyCertificate::sign(chain_id, version, hot(version as u32), &cold, INTENT_COMMITMENT, &salt).unwrap();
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
            [(KEY, DelegationBond::new(Amount::try_from(1000u64).unwrap(), identity, loc(CREATED)), BondStatus::Active)],
            std::iter::empty(),
            std::iter::empty(),
        );
        assert!(chain.hot_keys.is_empty());
        let height = Height(CREATED + 1);
        assert_eq!(invalid_in_order(&[publish(1)], height, &chain, &finalized_state.db), vec![0], "below version 2 in force");
        assert_eq!(invalid_in_order(&[publish(3)], height, &chain, &finalized_state.db), Vec::<usize>::new(), "above it");
    }

    /// A reward conversion is authorized only by the hot key its finalizer last published: as the
    /// chain the block extends holds it, or as a certificate earlier in the block replaces it.
    /// Not before the finalizer has published any, not by a key a later certificate replaced, not
    /// by another key, and not for another chain, bond key or amount.
    #[test]
    fn a_reward_conversion_is_authorized_only_by_the_current_hot_key() {
        use zcash_primitives::bft::{
            hot_key::{HotKeyCertificate, PublishedHotKey},
            identity::{cold_key_hash, identity_of},
            scheme::{ColdSecretKey, Scheme, SecretKey},
            sign_finalizer_reward_conversion,
        };
        use zcash_primitives::transaction::StakingAction;

        // Any intent commitment names an identity; this test checks no stamp.
        const INTENT_COMMITMENT: [u8; 32] = [0x43; 32];
        let cold = ColdSecretKey::from_cold_seed(&[0x40; 32]);
        let chain_id = Network::Mainnet.genesis_hash().0;
        let finalizer = PubKeyID(identity_of(&chain_id, &cold_key_hash(&cold.public_key()), &INTENT_COMMITMENT));
        let hot = |version| SecretKey::derive(Scheme::MlDsa44Ed25519, &[0x41; 32], version).unwrap();
        let other = SecretKey::derive(Scheme::MlDsa44Ed25519, &[0x42; 32], 0).unwrap();
        let finalized_state = finalized_state();
        let mut pools = ValueBalance::zero();
        pools.set_finalizer_rewards_amount(Amount::try_from(1000u64).unwrap());
        // A bond targets the finalizer, so it may publish a certificate.
        let finalizer_bond = DelegationBond::new(Amount::try_from(1000u64).unwrap(), finalizer, loc(CREATED));
        let mut chain = Chain::new(
            &Network::Mainnet,
            Height(CREATED),
            NoteCommitmentTrees::default(),
            Default::default(),
            pools,
            [(KEY, bond(), BondStatus::Active), (BondKey([2; 32]), finalizer_bond, BondStatus::Active)],
            [(finalizer, 1000)],
            std::iter::empty(),
        );
        let height = Height(CREATED + 1);
        let convert_signed = |key: &SecretKey, chain_id: &[u8; 32], amount_signed: u64| StakingAction::ConvertFinalizerRewardToDelegationBond {
            unique_pubkey: BondKey([3; 32]), signature: BondSignature::NIL, bond_salt: BondSalt([0; 32]), this_finalizer: finalizer,
            amount_zats: 100,
            finalizer_signature: sign_finalizer_reward_conversion(key, chain_id, finalizer, &BondKey([3; 32]), amount_signed).unwrap(),
        };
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

        // A certificate earlier in the block replaces the key for the conversions after it.
        let salt = std::env::temp_dir().join("zebra-state-test-blincs.salt");
        let certificate = HotKeyCertificate::sign(chain_id, 2, hot(2).public_key(), &cold, INTENT_COMMITMENT, &salt).unwrap();
        assert_eq!(certificate.identity(), finalizer.0);
        let publish = StakingAction::PublishHotKey(std::sync::Arc::new(certificate));
        assert_eq!(invalid(&chain, &[publish.clone(), convert(&hot(1))]), vec![1], "replaced earlier in the block");
        assert_eq!(invalid(&chain, &[publish, convert(&hot(2))]), Vec::<usize>::new(), "published earlier in the block");
    }

    /// Within one block, a certificate sees the stake the actions before it leave, and none after
    /// it: refused before the bond that targets its identity, taken after it, and refused after a
    /// retarget or unbond takes the only one away. A non-empty bank is stake too: taken with the
    /// bank alone, and refused once a conversion earlier in the block empties the bank into a bond
    /// that a retarget then takes away.
    #[test]
    fn a_hot_key_certificate_sees_the_stake_of_earlier_actions_in_its_block() {
        use zcash_primitives::bft::{
            hot_key::{HotKeyCertificate, PublishedHotKey},
            identity::{cold_key_hash, grind_intent_secret, intent_commitment},
            scheme::{ColdSecretKey, Scheme, SecretKey},
            sign_finalizer_reward_conversion,
        };
        use zcash_primitives::transaction::StakingAction;

        const NEW_KEY: BondKey = BondKey([0x70; 32]);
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
        let salt = std::env::temp_dir().join("zebra-state-test-blincs.salt");
        let hot = SecretKey::derive(Scheme::MlDsa44Ed25519, &[0x72; 32], 0).unwrap().public_key();
        let certificate = HotKeyCertificate::sign(chain_id, 0, hot, &cold, intent_commitment(&intent_secret), &salt).unwrap();
        assert_eq!(certificate.identity(), identity.0);
        let publish = StakingAction::PublishHotKey(std::sync::Arc::new(certificate));

        let finalized_state = finalized_state();
        let chain_with_bond = |target: PubKeyID| {
            Chain::new(
                &network,
                Height(CREATED),
                NoteCommitmentTrees::default(),
                Default::default(),
                ValueBalance::zero(),
                [(KEY, DelegationBond::new(Amount::try_from(1000u64).unwrap(), target, loc(CREATED)), BondStatus::Active)],
                std::iter::empty(),
                std::iter::empty(),
            )
        };
        let height = Height(CREATED + STAKING_ACTION_DELAY);
        let invalid = |chain: &Chain, actions: &[StakingAction]| invalid_in_order(actions, height, chain, &finalized_state.db);

        let create = StakingAction::CreateNewDelegationBond {
            amount_zats: 1000, unique_pubkey: NEW_KEY, bond_salt: BondSalt([0; 32]), target_finalizer: address, signature: BondSignature::NIL,
        };
        let unbonded = chain_with_bond(other_id);
        assert_eq!(invalid(&unbonded, &[publish.clone(), create.clone()]), vec![0], "the certificate before its bond");
        assert_eq!(invalid(&unbonded, &[create, publish.clone()]), Vec::<usize>::new(), "the bond, then the certificate");

        let retarget = |from, to| StakingAction::RetargetDelegationBond { unique_pubkey: KEY, signature: BondSignature::NIL, from_finalizer: from, to_finalizer: to, spends: None };
        assert_eq!(invalid(&unbonded, &[retarget(other, address), publish.clone()]), Vec::<usize>::new(), "retargeted to it, then the certificate");

        let bonded = chain_with_bond(identity);
        assert_eq!(invalid(&bonded, &[publish.clone()]), Vec::<usize>::new(), "bonded by the chain");
        assert_eq!(invalid(&bonded, &[retarget(address, other), publish.clone()]), vec![1], "retargeted away, then the certificate");
        let unbond = StakingAction::BeginDelegationUnbonding { unique_pubkey: KEY, signature: BondSignature::NIL, spends: None };
        assert_eq!(invalid(&bonded, &[unbond, publish]), vec![1], "unbonded, then the certificate");

        // The identity's bank alone: no bond targets it. It has published hot key version 0,
        // which authorizes conversions, so the certificate is of version 1.
        const CONVERTED_KEY: BondKey = BondKey([0x73; 32]);
        const BANK: u64 = 100;
        let hot_secret = |version| SecretKey::derive(Scheme::MlDsa44Ed25519, &[0x72; 32], version).unwrap();
        let certificate = HotKeyCertificate::sign(chain_id, 1, hot_secret(1).public_key(), &cold, intent_commitment(&intent_secret), &salt).unwrap();
        let publish = StakingAction::PublishHotKey(std::sync::Arc::new(certificate));
        let mut banked = Chain::new(
            &network,
            Height(CREATED),
            NoteCommitmentTrees::default(),
            Default::default(),
            ValueBalance::zero(),
            [(KEY, DelegationBond::new(Amount::try_from(1000u64).unwrap(), other_id, loc(CREATED)), BondStatus::Active)],
            [(identity, BANK)],
            std::iter::empty(),
        );
        banked.hot_keys.insert(identity, PublishedHotKey { key_version: 0, hot_key: hot_secret(0).public_key() });
        let convert = |amount_zats: u64| StakingAction::ConvertFinalizerRewardToDelegationBond {
            unique_pubkey: CONVERTED_KEY, signature: BondSignature::NIL, bond_salt: BondSalt([0; 32]), this_finalizer: identity,
            amount_zats,
            finalizer_signature: sign_finalizer_reward_conversion(&hot_secret(0), &chain_id, identity, &CONVERTED_KEY, amount_zats).unwrap(),
        };
        let retarget_converted = StakingAction::RetargetDelegationBond {
            unique_pubkey: CONVERTED_KEY, signature: BondSignature::NIL, from_finalizer: address, to_finalizer: other, spends: None,
        };
        assert_eq!(invalid(&banked, &[publish.clone()]), Vec::<usize>::new(), "a non-empty bank, then the certificate");
        assert_eq!(invalid(&banked, &[convert(BANK), publish.clone()]), Vec::<usize>::new(), "the bank converted to a bond, then the certificate");
        assert_eq!(
            invalid(&banked, &[convert(BANK / 10), retarget_converted.clone(), publish.clone()]),
            Vec::<usize>::new(),
            "part of the bank converted and retargeted away, then the certificate",
        );
        assert_eq!(
            invalid(&banked, &[convert(BANK), retarget_converted, publish]),
            vec![2],
            "the whole bank converted and retargeted away, then the certificate",
        );
    }
}
