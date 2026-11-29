//! `fin` database access and write methods.

use zebra_chain::block::{self, Height};

use crate::service::finalized_state::{
    disk_db::DiskWriteBatch,
    disk_format::fin::{FinKey, FinMarker},
    zebra_db::ZebraDb,
    TypedColumnFamily,
};

/// The name of the `fin` column family.
pub const CROSSLINK_FIN: &str = "crosslink_fin";

/// The type for reading `fin` from the database.
pub type CrosslinkFinCf<'cf> = TypedColumnFamily<'cf, FinKey, FinMarker>;

impl ZebraDb {
    /// The strongest remembered local fork-choice floor, including database depth commits.
    pub fn recovery_anchor(&self) -> Option<(Height, block::Hash)> {
        self.durable.as_ref().and_then(|db| db.cache_floor())
            .map(|marker| (marker.height, marker.hash))
            .into_iter().chain(self.crosslink_fin())
            .max_by_key(|(height, _)| *height)
    }

    /// Enforced even on trusted imports/checkpoint commits during cache reconstruction.
    pub fn check_durable_finality(&self, height: Height, hash: block::Hash) -> Result<(), crate::ValidateContextError> {
        if self.durable.is_some() {
            for (anchor_height, expected) in self.recovery_anchor().into_iter().chain(self.crosslink_fin()) {
                if height == anchor_height && hash != expected {
                    return Err(crate::ValidateContextError::DurableFinality { height, expected, actual: hash });
                }
            }
        }
        Ok(())
    }

    fn crosslink_fin_cf(&self) -> CrosslinkFinCf<'_> {
        CrosslinkFinCf::new(self.consensus_db(), CROSSLINK_FIN)
            .expect("column family was created when database was created")
    }

    /// The block `fin` names, or `None` on a node that has never finalized one.
    pub fn crosslink_fin(&self) -> Option<(Height, block::Hash)> {
        self.crosslink_fin_cf().zs_get(&FinKey).map(|m| (m.height, m.hash))
    }

    /// Move `fin` to `hash` at `height`. The caller has already checked that the new marker is a
    /// descendant of the old one (FINALITY.md §3.2); this only records the decision.
    pub fn write_crosslink_fin(
        &self,
        height: Height,
        hash: block::Hash,
    ) -> Result<(), rocksdb::Error> {
        let mut batch = DiskWriteBatch::new();
        // zs_insert writes into the batch and returns it; the batch is committed below.
        let _ = self.crosslink_fin_cf()
            .with_batch_for_writing(&mut batch)
            .zs_insert(&FinKey, &FinMarker { height, hash });
        self.consensus_db().write_synced(batch)
    }
}
