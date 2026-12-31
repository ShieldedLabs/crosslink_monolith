//! Ironwood notes that a test holds, and the staking transactions they pay for.
//!
//! No transparent value moves in a transaction with a staking action, so a test funds one from a
//! shielded coinbase output, which the next block may spend. The notes, proofs and signatures are
//! real. Their randomness is seeded, so a test builds the same bytes each time it runs.

use std::convert::Infallible;

use ::orchard::{
    keys::{FullViewingKey, Scope, SpendAuthorizingKey, SpendingKey},
    tree::{MerkleHashOrchard, MerklePath},
};
use incrementalmerkletree::{Hashable, Level};
use rand::{rngs::StdRng, SeedableRng};
use sapling_crypto::prover::mock::{MockOutputProver, MockSpendProver};
use zcash_primitives::{
    bft::{BondSigner, BondSigningKey},
    transaction::{
        builder::{BuildConfig, Builder, BundlePadding},
        fees::zip317::FeeRule,
        StakingAction,
    },
};
use zcash_protocol::{memo::MemoBytes, value::Zatoshis};
use zcash_transparent::builder::{NoPqKeys, TransparentSigningSet};

use crate::{
    amount::{Amount, NonNegative},
    block::{Block, Height},
    orchard::tree::{NoteCommitmentTree, Root},
    parameters::Network,
    transaction::{compat, Transaction, V7Coinbase},
    BoxError,
};

/// The bond signing key whose BLINCS seed is `seed`, made once a process: making one takes
/// far longer than signing with it, and tests sign with a few keys many times.
pub fn test_bond_signing_key(seed: [u8; 32]) -> BondSigningKey {
    static KEYS: std::sync::Mutex<Vec<([u8; 32], BondSigningKey)>> =
        std::sync::Mutex::new(Vec::new());
    let mut keys = KEYS.lock().expect("no test panics while holding the key cache");
    if let Some((_, key)) = keys.iter().find(|(known, _)| *known == seed) {
        return key.clone();
    }
    let key = BondSigningKey::from_seed(seed);
    keys.push((seed, key.clone()));
    key
}

/// An unspent coinbase note of the test's Ironwood key.
#[derive(Clone, Copy, Debug)]
pub struct IronwoodCoin {
    note: ::orchard::Note,
    position: usize,
    /// The size of the note commitment tree after the note's block. A spend proves its note in
    /// that tree, so it holds on every branch with that block.
    tree_size: usize,
}

impl IronwoodCoin {
    /// Returns the note's value in zatoshis.
    pub fn value(&self) -> u64 {
        self.note.value().inner()
    }

    /// Returns the note's position in the note commitment tree, which no other note of its chain
    /// has.
    pub fn position(&self) -> usize {
        self.position
    }
}

/// The Ironwood note commitment tree of a chain, and the coinbase notes in it that the test's key
/// can spend.
#[derive(Clone, Debug, Default)]
pub struct IronwoodCoins {
    tree: NoteCommitmentTree,
    leaves: Vec<MerkleHashOrchard>,
    unspent: Vec<IronwoodCoin>,
}

impl IronwoodCoins {
    fn spending_key() -> SpendingKey {
        SpendingKey::from_bytes([7; 32]).expect("the bytes are a valid Orchard spending key")
    }

    /// Returns the address of the test's key.
    fn address() -> ::orchard::Address {
        FullViewingKey::from(&Self::spending_key()).address_at(0u32, Scope::External)
    }

    /// Returns the root of the note commitment tree.
    pub fn root(&self) -> Root {
        self.tree.root()
    }

    /// Returns the unspent coinbase notes of the test's key, oldest first.
    pub fn unspent(&self) -> &[IronwoodCoin] {
        &self.unspent
    }

    /// Adds the next block of the chain.
    pub fn push_block(&mut self, block: &Block) {
        if block
            .transactions
            .iter()
            .all(|transaction| transaction.ironwood_bundle().is_none())
        {
            return;
        }

        for commitment in block.ironwood_note_commitments() {
            self.tree
                .append(commitment)
                .expect("the tree of a test chain has room");
        }

        let viewing_key = FullViewingKey::from(&Self::spending_key());
        let incoming_key = viewing_key.to_ivk(Scope::External);
        let mut received = Vec::new();
        for transaction in &block.transactions {
            let Some(bundle) = transaction.ironwood_bundle() else {
                continue;
            };
            for (index, action) in bundle.actions().iter().enumerate() {
                self.unspent
                    .retain(|coin| coin.note.nullifier(&viewing_key) != *action.nullifier());
                if transaction.is_coinbase() {
                    if let Some((note, ..)) = bundle.decrypt_output_with_key(index, &incoming_key) {
                        received.push((note, self.leaves.len()));
                    }
                }
                self.leaves.push(MerkleHashOrchard::from_cmx(action.cmx()));
            }
        }

        let tree_size = self.leaves.len();
        self.unspent
            .extend(received.into_iter().map(|(note, position)| IronwoodCoin {
                note,
                position,
                tree_size,
            }));
    }

    /// Returns the path from `coin` to the root of the tree after its block.
    fn path(&self, coin: &IronwoodCoin) -> MerklePath {
        let mut nodes = self.leaves[..coin.tree_size].to_vec();
        let mut position = coin.position;
        let siblings = std::array::from_fn(|level| {
            let level = Level::from(u8::try_from(level).expect("the tree has 32 levels"));
            let empty = MerkleHashOrchard::empty_root(level);
            let sibling = *nodes.get(position ^ 1).unwrap_or(&empty);
            nodes = nodes
                .chunks(2)
                .map(|pair| {
                    MerkleHashOrchard::combine(level, &pair[0], pair.get(1).unwrap_or(&empty))
                })
                .collect();
            position /= 2;
            sibling
        });

        let position = u32::try_from(coin.position).expect("a test chain has few notes");
        MerklePath::from_parts(position, siblings)
    }

    /// Builds the coinbase transaction that `coinbase` describes, with its whole payout in `count`
    /// notes of the test's key. The first note also gets what an equal division leaves over.
    pub fn coinbase(
        network: &Network,
        coinbase: V7Coinbase,
        count: usize,
    ) -> Result<Transaction, BoxError> {
        let payout = u64::from(coinbase.payout()?);
        let count = u64::try_from(count)?;
        let share = payout / count;
        let mut ironwood_outputs = Vec::new();
        for index in 0..count {
            let value = if index == 0 {
                payout - share * (count - 1)
            } else {
                share
            };
            let value = Amount::<NonNegative>::try_from(value)?;
            ironwood_outputs.push((Self::address(), value));
        }
        let coinbase = V7Coinbase {
            ironwood_outputs,
            ..coinbase
        };

        // Bundles built from equal seeds can repeat the nullifiers of their padding notes. A chain
        // has one coinbase at each height, and `staking_transaction` uses seeds above any height.
        let rng = StdRng::seed_from_u64(coinbase.height.0.into());
        Transaction::v7_coinbase_with_rng(network, &coinbase, rng)
    }

    /// Builds a transaction for a block at `height` that spends `coin`, carries `action`, pays the
    /// ZIP 317 conventional fee, and returns the rest to the test's key. `bond_key` signs the
    /// action, and is `None` exactly for an action that no bond key signs.
    pub fn staking_transaction(
        &self,
        network: &Network,
        height: Height,
        coin: &IronwoodCoin,
        action: &StakingAction,
        bond_key: Option<BondSigningKey>,
    ) -> Result<Transaction, BoxError> {
        let spending_key = Self::spending_key();
        let viewing_key = FullViewingKey::from(&spending_key);
        let path = self.path(coin);
        let anchor = path.root(coin.note.commitment().into());

        let builder = |change: Zatoshis| -> Result<_, BoxError> {
            let mut builder = Builder::new(
                network,
                compat::height_to_block_height(height),
                BuildConfig::Standard {
                    sapling_anchor: None,
                    orchard_anchor: None,
                    ironwood_anchor: Some(anchor),
                    orchard_padding: BundlePadding::DEFAULT,
                    ironwood_padding: BundlePadding::DEFAULT,
                },
            );
            builder
                .add_ironwood_spend::<Infallible>(viewing_key.clone(), coin.note, path.clone())
                .map_err(|error| format!("{error:?}"))?;
            builder
                .add_ironwood_output::<Infallible>(
                    None,
                    Self::address(),
                    change,
                    MemoBytes::empty(),
                )
                .map_err(|error| format!("{error:?}"))?;
            builder.put_staking_action(
                action.clone(),
                bond_key
                    .clone()
                    .map(|key| Box::new(key) as Box<dyn BondSigner>),
            );
            Ok(builder)
        };

        // The fee depends on the transaction's shape, which the change's value leaves alone.
        let fee = builder(Zatoshis::ZERO)?
            .get_fee(&FeeRule::standard())
            .map_err(|error| format!("{error:?}"))?;
        let from_pools: i64 = action
            .value_pool_deltas()
            .ok_or("the action's amount is outside the monetary range")?
            .iter()
            .map(|(_, delta)| i64::from(*delta))
            .sum();
        let change = i64::try_from(coin.value())? + from_pools - i64::try_from(u64::from(fee))?;
        let change = Zatoshis::from_nonnegative_i64(change)
            .map_err(|_| "the note does not cover the action's amount and the fee")?;

        let seed = (1 << 32) + u64::try_from(coin.position)?;
        let build_result = builder(change)?
            .build(
                &TransparentSigningSet::new(),
                &NoPqKeys,
                &[],
                &[SpendAuthorizingKey::from(&spending_key)],
                StdRng::seed_from_u64(seed),
                &MockSpendProver,
                &MockOutputProver,
                &FeeRule::standard(),
            )
            .map_err(|error| format!("{error:?}"))?;

        Ok(Transaction(build_result.transaction().clone()))
    }
}
