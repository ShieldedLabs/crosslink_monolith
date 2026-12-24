//! Times the node's own payout, `zebra_state::update_bonds_with_pos_issuance`, at growing bond
//! counts: the in-memory part of today's per-block cost. The node also writes every paid bond
//! to its database when the block is finalized; that is not timed here. Ignored by default:
//! `cargo test -p bond-accel --profile release-iter --test node_cost -- --ignored --nocapture`.

use std::collections::HashMap;
use std::time::Instant;

use rand::{RngExt, SeedableRng};
use rand_chacha::ChaCha20Rng;
use zebra_chain::amount::{Amount, NonNegative};
use zebra_chain::block::{Height, PubKeyID};
use zebra_chain::parameters::testnet::{ConfiguredActivationHeights, RegtestParameters};
use zebra_chain::parameters::Network;
use zebra_state::{BondKey, BondStatusInChain, Bond, TransactionLocation};

fn key(tag: u8, id: u32) -> [u8; 32] {
    let mut k = [0u8; 32];
    k[0] = tag;
    k[1..5].copy_from_slice(&id.to_be_bytes());
    k
}

#[test]
#[ignore]
fn node_payout_cost() {
    let network = Network::new_regtest(RegtestParameters {
        activation_heights: ConfiguredActivationHeights {
            nu8: Some(1),
            crosslink: zcash_primitives::bft::PROTOTYPE_PARAMETERS.bootstrap.activation_height(),
            ..Default::default()
        },
        crosslink: Some(zcash_primitives::bft::PROTOTYPE_PARAMETERS),
        ..Default::default()
    });
    println!("| bonds | finalizers | node payout µs/block |");
    println!("|---|---|---|");
    for (bonds, finalizers) in [(10_000u32, 1_000u32), (100_000, 1_000), (1_000_000, 1_000), (1_000_000, 100_000)] {
        let mut rng = ChaCha20Rng::seed_from_u64(7);
        let mut map: HashMap<BondKey, (Bond, BondStatusInChain)> = HashMap::with_capacity(bonds as usize);
        for b in 0..bonds {
            let bond = Bond {
                amount: Amount::<NonNegative>::try_from(10u64.pow(rng.random_range(6..=11))).expect("valid amount"),
                target_finalizer: PubKeyID(key(2, rng.random_range(0..finalizers))),
                created_at: TransactionLocation::from_usize(Height(1), 0),
                bond_txid: None,
            };
            map.insert(BondKey(key(1, b)), (bond, BondStatusInChain::Active));
        }
        let mut banks: HashMap<PubKeyID, u64> = HashMap::new();
        for _ in 0..5 {
            zebra_state::update_bonds_with_pos_issuance(&network, 20_833_333, &mut map, &mut banks);
        }
        const BLOCKS: u32 = 20;
        let t = Instant::now();
        for _ in 0..BLOCKS {
            zebra_state::update_bonds_with_pos_issuance(&network, 20_833_333, &mut map, &mut banks);
        }
        println!("| {bonds} | {finalizers} | {:.0} |", t.elapsed().as_secs_f64() * 1e6 / BLOCKS as f64);
    }
}
