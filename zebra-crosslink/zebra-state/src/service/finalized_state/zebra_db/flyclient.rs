//! The FlyClient node store: every perfect subtree of the ZIP 221 history trees, which is what
//! a proof of the chain's work is cut from (`new_network::flyclient`). The `history_tree` column
//! family keeps only the current tree's peaks.

use std::sync::Arc;

use zebra_chain::{
    block::{Block, Height},
    history_tree::HistoryTree,
    parameters::Network,
    primitives::zcash_history::BlockCommitmentTreeRoots,
};

use crate::{
    new_network::flyclient::{completed_nodes, epoch_of, Node},
    service::finalized_state::{
        disk_db::DiskWriteBatch,
        disk_format::{FromDisk, IntoDisk, RawBytes},
        zebra_db::ZebraDb,
        TypedColumnFamily,
    },
};

/// The name of the FlyClient node column family: (height of the subtree's last block, level) ->
/// the node, in ZIP 221's serialization. A subtree at level `l` holds `1 << l` blocks.
pub const FLYCLIENT_NODE_BY_END_HEIGHT: &str = "flyclient_node_by_end_height";

/// A FlyClient node's key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlyclientNodeKey {
    /// The height of the last block under the node.
    pub end_height: Height,
    /// The node's level: 0 is a block's leaf.
    pub level: u8,
}

impl IntoDisk for FlyclientNodeKey {
    type Bytes = [u8; 5];

    fn as_bytes(&self) -> Self::Bytes {
        let h = self.end_height.0.to_be_bytes();
        [h[0], h[1], h[2], h[3], self.level]
    }
}

impl FromDisk for FlyclientNodeKey {
    fn from_bytes(bytes: impl AsRef<[u8]>) -> Self {
        let b: [u8; 5] = bytes.as_ref().try_into().expect("a FlyClient node key is 5 bytes");
        Self { end_height: Height(u32::from_be_bytes([b[0], b[1], b[2], b[3]])), level: b[4] }
    }
}

/// The type for reading FlyClient nodes from the database.
pub type FlyclientNodeCf<'cf> = TypedColumnFamily<'cf, FlyclientNodeKey, RawBytes>;

impl ZebraDb {
    fn flyclient_node_cf(&self) -> FlyclientNodeCf<'_> {
        FlyclientNodeCf::new(&self.db, FLYCLIENT_NODE_BY_END_HEIGHT)
            .expect("column family was created when database was created")
    }

    /// The serialized node of the perfect subtree at `level` ending at `end_height`.
    pub fn flyclient_node(&self, end_height: Height, level: u8) -> Option<Vec<u8>> {
        self.flyclient_node_cf()
            .zs_get(&FlyclientNodeKey { end_height, level })
            .map(|bytes| bytes.raw_bytes().clone())
    }

    /// Whether every finalized block has its nodes: false while a database from an earlier
    /// format is still being backfilled.
    pub fn flyclient_nodes_ready(&self) -> bool {
        self.finished_format_upgrades()
    }
}

impl DiskWriteBatch {
    /// Adds the nodes `block` completes. `left` supplies the perfect subtrees to its left, by
    /// first leaf and level within the block's tree.
    pub fn insert_flyclient_nodes(
        &mut self,
        db: &ZebraDb,
        network: &Network,
        block: &Arc<Block>,
        roots: BlockCommitmentTreeRoots,
        left: &impl Fn(u32, u32) -> Option<Node>,
    ) {
        let Some(height) = block.coinbase_height() else { return };
        let Some(epoch) = epoch_of(network, height.0) else { return };
        let Some(leaf) = Node::from_block(network, block.clone(), roots) else { return };
        let Some(nodes) = completed_nodes(height.0 - epoch.start, leaf, left) else {
            tracing::warn!(?height, "missing history tree nodes to the left of a block; it gets no FlyClient nodes");
            return;
        };
        let mut cf = db.flyclient_node_cf().with_batch_for_writing(self);
        for (level, node) in nodes.iter().enumerate() {
            let key = FlyclientNodeKey { end_height: height, level: level as u8 };
            cf = cf.zs_insert(&key, &RawBytes::new_raw_bytes(node.to_bytes()));
        }
    }

    /// Adds the nodes `block` completes as it is committed. `tip_tree` is the history tree
    /// before the block, whose peaks are the subtrees to the block's left.
    pub fn prepare_flyclient_nodes_batch(
        &mut self,
        db: &ZebraDb,
        network: &Network,
        block: &Arc<Block>,
        roots: BlockCommitmentTreeRoots,
        tip_tree: &HistoryTree,
    ) {
        let Some(epoch) = block.coinbase_height().and_then(|height| epoch_of(network, height.0)) else { return };
        let peaks: Vec<Node> = tip_tree
            .as_ref()
            .map(|tree| tree.peaks().values().filter_map(|peak| Node::from_peak(epoch.upgrade, peak)).collect())
            .unwrap_or_default();
        let left = |first_leaf: u32, level: u32| {
            let start = u64::from(epoch.start + first_leaf);
            let end = start + (1u64 << level) - 1;
            peaks.iter().find(|node| (node.v1().start_height, node.v1().end_height) == (start, end)).cloned()
        };
        self.insert_flyclient_nodes(db, network, block, roots, &left);
    }
}
