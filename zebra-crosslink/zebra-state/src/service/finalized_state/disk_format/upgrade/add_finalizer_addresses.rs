//! Backfill the `finalizer_address_by_key` index for existing databases.
//!
//! Databases written by format 31.3.0 and later index every finalized Create target and
//! Redelegate from/to [`FinalizerAddress`](zcash_primitives::bft::FinalizerAddress) as each block
//! is committed. A database from an earlier format has the column family created empty when it
//! is opened, so this upgrade rescans the staking actions of every finalized block up to the
//! initial tip and indexes them in block order, keeping the first address per identity whose
//! stamp passes on the database's chain.
//! Blocks committed while the upgrade runs are indexed by the normal commit path.

use crossbeam_channel::{Receiver, TryRecvError};
use semver::Version;

use zebra_chain::block::Height;

use crate::{
    service::finalized_state::{DiskWriteBatch, ZebraDb},
    HashOrHeight,
};

use super::{CancelFormatChange, DiskFormatUpgrade};

/// Implements [`DiskFormatUpgrade`] for backfilling the finalizer address index.
pub struct Upgrade;

impl DiskFormatUpgrade for Upgrade {
    fn version(&self) -> Version {
        Version::new(31, 3, 0)
    }

    fn description(&self) -> &'static str {
        "add finalizer address by key index (backfill from finalized staking actions)"
    }

    #[allow(clippy::unwrap_in_result)]
    fn run(
        &self,
        initial_tip_height: Height,
        db: &ZebraDb,
        cancel_receiver: &Receiver<CancelFormatChange>,
    ) -> Result<(), CancelFormatChange> {
        // Genesis never carries staking actions (its bond batch is skipped at commit).
        for height in 1..=initial_tip_height.0 {
            check_cancelled(cancel_receiver)?;

            let Some(block) = db
                .block(HashOrHeight::Height(Height(height)))
                .expect("finalized blocks are readable")
            else {
                continue;
            };
            let mut actions = block
                .transactions
                .iter()
                .filter_map(|tx| tx.staking_action())
                .peekable();
            if actions.peek().is_none() {
                continue;
            }

            // One batch per block: the next block's first-seen check reads this one's writes.
            let mut batch = DiskWriteBatch::new();
            batch.prepare_finalizer_addresses_batch(db, actions);
            db.write_batch(batch)
                .expect("backfilling finalizer addresses should always succeed");
        }

        Ok(())
    }

    fn validate(
        &self,
        db: &ZebraDb,
        cancel_receiver: &Receiver<CancelFormatChange>,
    ) -> Result<Result<(), String>, CancelFormatChange> {
        // Every row's address must pass its stamp on the database's chain and be keyed by the
        // identity it names there: the index may only ever hold addresses consensus takes.
        let chain_id = db.network().genesis_hash().0;
        for (key, address) in db.all_finalizer_addresses() {
            check_cancelled(cancel_receiver)?;

            match address.checked_identity(&chain_id) {
                None => {
                    return Ok(Err(format!(
                        "finalizer address for identity {} fails its stamp",
                        key
                    )))
                }
                Some(identity) if identity != key => {
                    return Ok(Err(format!(
                        "finalizer address for identity {} is keyed under the wrong identity",
                        key
                    )))
                }
                Some(_) => {}
            }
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

#[cfg(test)]
mod tests {
    use zcash_primitives::bft::{identity::grind_intent_secret, FinalizerAddress, PubKeyID};
    use zebra_chain::parameters::Network;

    use crate::{service::finalized_state::FinalizedState, Config};

    use super::*;

    /// An address whose stamp passes on mainnet, the test database's chain, and its identity.
    fn address(secret: u8) -> (FinalizerAddress, PubKeyID) {
        let chain_id = Network::Mainnet.genesis_hash().0;
        let (_, intent_secret) = grind_intent_secret(&[secret; 32], &chain_id, &[secret; 32]);
        let address = FinalizerAddress { cold_key_hash: [secret; 32], intent_secret };
        (address, address.identity(&chain_id))
    }

    fn validate(db: &ZebraDb) -> Result<(), String> {
        let (_cancel_sender, cancel_receiver) = crossbeam_channel::bounded(1);
        Upgrade.validate(db, &cancel_receiver).expect("not cancelled")
    }

    #[test]
    fn validate_rejects_failing_or_misfiled_addresses() {
        // No format checks of its own: the test plants invalid addresses and validates them
        // itself, and the check a shutdown runs would panic on what it leaves behind.
        let state = FinalizedState::new_with_debug(
            &Config::ephemeral(),
            &Network::Mainnet,
            true,
            false,
        )
        .expect("opening an ephemeral database should succeed");
        let db = &state.db;
        let ((a, a_identity), (b, b_identity)) = (address(1), address(2));
        let insert = |key: PubKeyID, address: FinalizerAddress| {
            db.finalizer_address_by_key_cf()
                .new_batch_for_writing()
                .zs_insert(&key, &address)
                .write_batch()
                .unwrap();
        };

        assert_eq!(validate(db), Ok(()));
        insert(a_identity, a);
        assert_eq!(validate(db), Ok(()));

        let mut failing = b;
        failing.intent_secret[0] ^= 1;
        insert(b_identity, failing);
        assert!(validate(db).unwrap_err().contains("fails its stamp"));

        insert(b_identity, a);
        assert!(validate(db).unwrap_err().contains("wrong identity"));
    }
}
