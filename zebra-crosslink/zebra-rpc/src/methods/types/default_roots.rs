//! The `DefaultRoots` type is part of the `getblocktemplate` RPC method output.

use std::iter;

use derive_getters::Getters;
use derive_new::new;
use zebra_chain::{
    amount::NegativeOrZero,
    block::{
        self,
        merkle::{self, AuthDataRoot, AUTH_DIGEST_PLACEHOLDER},
        ChainHistoryBlockTxAuthCommitmentHash, ChainHistoryMmrRootHash, FatPointerToTFC,
        Height,
    },
    parameters::{Network, NetworkUpgrade},
    transaction::VerifiedUnminedTx,
};

use crate::client::TransactionTemplate;

/// The block header roots for the transactions in a block template.
///
/// If the transactions in the block template are modified, these roots must be recalculated
/// [according to the specification](https://zcash.github.io/rpc/getblocktemplate.html).
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, Getters, new)]
pub struct DefaultRoots {
    /// The merkle root of the transaction IDs in the block.
    /// Used in the new block's header.
    #[serde(rename = "merkleroot")]
    #[serde(with = "hex")]
    #[getter(copy)]
    pub(crate) merkle_root: merkle::Root,

    /// The root of the merkle mountain range of the chain history roots from the last network upgrade to the previous block.
    /// Unlike the other roots, this not cover any data from this new block, only from previous blocks.
    #[serde(rename = "chainhistoryroot")]
    #[serde(with = "hex")]
    #[getter(copy)]
    pub(crate) chain_history_root: ChainHistoryMmrRootHash,

    /// The merkle root of the authorizing data hashes of the transactions in the new block.
    #[serde(rename = "authdataroot")]
    #[serde(with = "hex")]
    #[getter(copy)]
    pub(crate) auth_data_root: AuthDataRoot,

    /// The block commitment for the new block's header.
    /// This hash covers `chain_history_root`, `auth_data_root`, `fat_pointer_digest` and
    /// `fat_pointer_commitment`.
    ///
    /// `merkle_root` has its own field in the block header.
    #[serde(rename = "blockcommitmentshash")]
    #[serde(with = "hex")]
    #[getter(copy)]
    pub(crate) block_commitments_hash: ChainHistoryBlockTxAuthCommitmentHash,

    /// The value in ZIP 244's terminator slot, in display order: the fat pointer's digest from
    /// `FeaturenetUpgrade2` until `FeaturenetUpgrade5`, then zero until the history upgrade, then the
    /// Crosslink extension digest. Pools recomputing the
    /// commitment need it.
    #[serde(rename = "fatpointerdigest")]
    #[serde(with = "hex")]
    #[getter(copy)]
    pub(crate) fat_pointer_digest: [u8; 32],

    /// The fat pointer's half of the commitment, in display order, from `FeaturenetUpgrade5` for
    /// a non-null pointer only. The commitment is then
    /// `H(H(chainhistoryroot ‖ authdataroot ‖ fatpointerdigest) ‖ fatpointercommitment)`.
    #[serde(rename = "fatpointercommitment", default, skip_serializing_if = "Option::is_none")]
    #[new(default)]
    pub(crate) fat_pointer_commitment: Option<String>,

    /// The branch-local root including the proposed citation, in display order.
    #[serde(rename = "fatpointerhistoryroot", default, skip_serializing_if = "Option::is_none")]
    #[new(default)]
    pub(crate) fat_pointer_history_root: Option<String>,
}

impl DefaultRoots {
    /// Creates a new [`DefaultRoots`] instance from the given coinbase tx template.
    pub fn from_coinbase(
        net: &Network,
        height: Height,
        coinbase: &TransactionTemplate<NegativeOrZero>,
        chain_history_root: Option<ChainHistoryMmrRootHash>,
        mempool_txs: &[VerifiedUnminedTx],
        fat_pointer: &FatPointerToTFC,
        history_root: Option<[u8; 32]>,
    ) -> Result<Self, block::CommitmentError> {
        let chain_history_root = chain_history_root
            .or_else(|| {
                (NetworkUpgrade::Heartwood.activation_height(net) == Some(height))
                    .then_some(block::CHAIN_HISTORY_ACTIVATION_RESERVED.into())
            })
            .expect("history root is required for block templates");

        // TODO:
        // Computing `auth_data_root` and `merkle_root` gets more expensive as `mempool_txs` grows.
        // It might be worth doing it in rayon.

        let auth_data_root = iter::once(coinbase.auth_digest)
            .chain(mempool_txs.iter().map(|tx| {
                tx.transaction
                    .id
                    .auth_digest()
                    .unwrap_or(AUTH_DIGEST_PLACEHOLDER)
            }))
            .collect();

        let uses_bft_info = block::uses_bft_info_commitment(net, height, fat_pointer);
        let fat_pointer_digest = if let Some(root) = history_root {
            block::fat_pointer_history::crosslink(&root)
        } else if uses_bft_info {
            [0; 32]
        } else {
            block::fat_pointer_digest_at(net, height, fat_pointer)
        };

        Ok(Self {
            merkle_root: iter::once(coinbase.hash)
                .chain(mempool_txs.iter().map(|tx| tx.transaction.id.mined_id()))
                .collect(),
            chain_history_root,
            auth_data_root,
            // Key off *being at* the Heartwood activation height, not off `current()` returning
            // `Heartwood`. `current()` returns the latest upgrade active at a height, so on a
            // network that activates several upgrades at the same low height -- Regtest, and
            // Crosslink's testnets, which activate everything at height 0/1 -- it returns NU5+
            // here and this template would carry a computed commitment. The validator
            // (`Commitment::from_bytes`) expects the reserved all-zero value at the Heartwood
            // activation height regardless of which upgrade is current, so the miner would build
            // blocks its own node rejects with `InvalidChainHistoryActivationReserved`.
            block_commitments_hash: if Some(height)
                == NetworkUpgrade::Heartwood.activation_height(net)
                && chain_history_root == block::CHAIN_HISTORY_ACTIVATION_RESERVED.into()
            {
                block::CHAIN_HISTORY_ACTIVATION_RESERVED.into()
            } else {
                block::block_commitments_at(
                    net,
                    height,
                    &chain_history_root,
                    &auth_data_root,
                    fat_pointer,
                    history_root,
                )?
            },
            fat_pointer_digest: {
                let mut display_order = fat_pointer_digest;
                display_order.reverse();
                display_order
            },
            fat_pointer_commitment: uses_bft_info.then(|| {
                let mut display_order = block::fat_pointer_commitment(fat_pointer);
                display_order.reverse();
                hex::encode(display_order)
            }),
            fat_pointer_history_root: history_root.map(|mut root| {
                root.reverse();
                hex::encode(root)
            }),
        })
    }
}
