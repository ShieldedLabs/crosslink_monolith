//! Backfill the `flyclient_node_by_end_height` column family for existing databases.
//!
//! Databases written by format 32.1.0 and later store the history tree nodes each block
//! completes as the block is committed. A database from an earlier format has the column family
//! created empty when it is opened, so this upgrade rebuilds the nodes of every finalized block
//! up to the initial tip, in height order: each block's nodes are folded from the nodes of the
//! blocks before it. Blocks committed while the upgrade runs get theirs from the commit path,
//! which reads the history tree's peaks and not this column family.

use crossbeam_channel::{Receiver, TryRecvError};
use semver::Version;

use zebra_chain::{block::Height, primitives::zcash_history::BlockCommitmentTreeRoots};

use crate::{
    new_network::flyclient::{epoch_of, root, Node},
    service::finalized_state::{DiskWriteBatch, ZebraDb},
    HashOrHeight,
};

use super::{CancelFormatChange, DiskFormatUpgrade};

/// Implements [`DiskFormatUpgrade`] for backfilling the FlyClient nodes.
pub struct Upgrade;

fn stored_node(db: &ZebraDb, height: u32) -> impl Fn(u32, u32) -> Option<Node> + '_ {
    let epoch = epoch_of(&db.network(), height);
    move |first_leaf, level| {
        let epoch = epoch?;
        let end_height = epoch.start + first_leaf + ((1u32 << level) - 1);
        Node::read(epoch.upgrade, &db.flyclient_node(Height(end_height), level as u8)?)
    }
}

impl DiskFormatUpgrade for Upgrade {
    fn version(&self) -> Version {
        Version::new(32, 1, 0)
    }

    fn description(&self) -> &'static str {
        "add FlyClient history tree nodes (backfill from finalized blocks)"
    }

    #[allow(clippy::unwrap_in_result)]
    fn run(
        &self,
        initial_tip_height: Height,
        db: &ZebraDb,
        cancel_receiver: &Receiver<CancelFormatChange>,
    ) -> Result<(), CancelFormatChange> {
        let network = db.network();
        for height in 1..=initial_tip_height.0 {
            check_cancelled(cancel_receiver)?;

            let height = Height(height);
            // Written by an earlier run that was cancelled part-way, or by the commit path.
            if db.flyclient_node(height, 0).is_some() {
                continue;
            }
            let Some(block) = db
                .block(HashOrHeight::Height(height))
                .expect("finalized blocks are readable")
            else {
                continue;
            };
            let (Some(sapling), Some(orchard), Some(ironwood)) = (
                db.sapling_tree_by_height(&height),
                db.orchard_tree_by_height(&height),
                db.ironwood_tree_by_height(&height),
            ) else {
                continue;
            };

            // One batch per block: the next block's nodes are folded from this one's.
            let mut batch = DiskWriteBatch::new();
            batch.insert_flyclient_nodes(
                db,
                &network,
                &block,
                BlockCommitmentTreeRoots {
                    sapling: &sapling.root(),
                    orchard: &orchard.root(),
                    ironwood: &ironwood.root(),
                },
                &stored_node(db, height.0),
            );
            db.write_batch(batch)
                .expect("backfilling FlyClient nodes should always succeed");
        }

        Ok(())
    }

    fn validate(
        &self,
        db: &ZebraDb,
        cancel_receiver: &Receiver<CancelFormatChange>,
    ) -> Result<Result<(), String>, CancelFormatChange> {
        check_cancelled(cancel_receiver)?;

        // The stored nodes must fold to the root the tip's own history tree has. The height
        // comes from the tree, so a block committed meanwhile cannot make the two disagree.
        let tree = db.history_tree();
        let Some(tree) = tree.as_ref().as_ref() else {
            return Ok(Ok(()));
        };
        let tip = tree.current_height();
        let Some(epoch) = epoch_of(&db.network(), tip.0) else {
            return Ok(Ok(()));
        };
        let stored = root(epoch.leaves, &stored_node(db, tip.0)).map(|node| node.hash());
        let expected = Some(<[u8; 32]>::from(tree.hash()));
        if stored != expected {
            return Ok(Err(format!(
                "FlyClient nodes at {tip:?} fold to {stored:?}, but the history tree's root is {expected:?}"
            )));
        }

        Ok(Ok(()))
    }
}

fn check_cancelled(
    cancel_receiver: &Receiver<CancelFormatChange>,
) -> Result<(), CancelFormatChange> {
    match cancel_receiver.try_recv() {
        Err(TryRecvError::Empty) => Ok(()),
        _ => Err(CancelFormatChange),
    }
}
