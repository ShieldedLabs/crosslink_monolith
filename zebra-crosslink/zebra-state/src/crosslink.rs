//! Types & commands for crosslink

pub use zcash_primitives::bft::{FinalizerRecencyStatus, TFLRecencyStatus, ScanBond, ScanInfo, WalletSendReply, WalletSpendableFunds, WalletStakingActionReply, WalletStakingPositions};

/// The finality status of a block
#[derive(Debug, PartialEq, Eq, Clone, serde::Serialize, serde::Deserialize)]
pub enum TFLBlockFinality {
    // TODO: rename?
    /// The block height is above the finalized height, or nothing is finalized yet, so it's
    /// not yet determined whether or not it will be finalized.
    NotYetFinalized,

    /// The block is finalized: it's height is below the finalized height and
    /// it is in the best chain.
    Finalized,

    /// The block cannot be finalized: it's height is below the finalized height and
    /// it is not in the best chain.
    CantBeFinalized,
}

/// A chain prefix file that was written.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ChainPrefixExport {
    /// Where the file is, on the node's machine.
    pub path: String,
    /// The height of the last PoW block in the file.
    pub tip_height: u32,
    /// The hash of the last PoW block in the file.
    pub tip_hash: String,
    /// How many PoW blocks the file holds, genesis included.
    pub pow_blocks: usize,
    /// How many decided TFCs the file holds.
    #[serde(rename = "bft_blocks")]
    pub tfcs: usize,
    /// The rule that chose the TFCs: `cited`, `supported`, `none`, or a count.
    pub bft_cutoff: String,
    /// The file's size.
    pub bytes: usize,
}
