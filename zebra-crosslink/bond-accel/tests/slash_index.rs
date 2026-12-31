//! The slash index finds exactly the bonds the definition does: at random heights, for random
//! finalizers, its burn set equals a scan of every bond's targeting history.

use bond_accel::slash_index::{BruteSlash, SlashIndex};
use bond_accel::workload::{Action, Spec};
use rand::{RngExt, SeedableRng};
use rand_chacha::ChaCha20Rng;

const WINDOW: u32 = 500;

#[test]
fn slash_index_matches_the_definition() {
    let mut rng = ChaCha20Rng::seed_from_u64(5);
    for spec in Spec::presets(1.0) {
        let (mut index, mut brute) = (SlashIndex::new(WINDOW), BruteSlash::new(WINDOW));
        let (mut max_entries, mut queries, mut burned) = (0usize, 0u64, 0u64);
        let max_fin = spec.finalizers + spec.blocks + 1;
        for (h, block) in spec.generate().iter().enumerate() {
            let h = h as u32;
            index.prune(h);
            for a in &block.actions {
                match *a {
                    Action::Create { bond, finalizer, .. } => {
                        index.create(bond, finalizer);
                        brute.create(bond, finalizer, h);
                    }
                    Action::Redelegate { bond, to } => {
                        index.redelegate(bond, to, h);
                        brute.redelegate(bond, to, h);
                    }
                    Action::Unbond { bond } | Action::Burn { bond } => {
                        index.remove(bond);
                        brute.remove(bond);
                    }
                    _ => unreachable!("presets neither withdraw nor convert"),
                }
            }
            max_entries = max_entries.max(index.entries());
            if rng.random::<f64>() < 0.1 {
                let f = rng.random_range(0..max_fin.min(spec.finalizers + h + 1));
                let set = index.burn_set(f, h);
                assert_eq!(set, brute.burn_set(f, h), "{}: burn set for finalizer {f} at height {h}", spec.name);
                queries += 1;
                burned += set.len() as u64;
            }
        }
        println!(
            "{}: {} queries, {} bonds in burn sets, {} departure entries scanned, at most {} index entries",
            spec.name, queries, burned, index.scanned, max_entries
        );
    }
}
