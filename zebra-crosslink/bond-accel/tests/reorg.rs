//! The share pool's undo journal reverts blocks exactly. At random heights the run undoes up to
//! 30 blocks, checks the state equals a snapshot taken at that height, then replays the same
//! blocks and checks it reaches the same states again.

use bond_accel::share_pool::{BankRep, Options, SharePool};
use bond_accel::workload::{Action, Block, Spec};
use bond_accel::{BankEarns, Dust, Model, Policy};
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha20Rng;

const DEPTH: usize = 1000;

fn apply(m: &mut SharePool, block: &Block) {
    m.begin_block(DEPTH);
    for a in &block.actions {
        match *a {
            Action::Create { bond, amount, finalizer } => m.create(bond, amount, finalizer),
            Action::Retarget { bond, to } => m.retarget(bond, to),
            Action::Unbond { bond } => {
                m.unbond(bond);
            }
            Action::Burn { bond } => {
                m.burn(bond);
            }
        }
    }
    m.pay(block.pos_total);
}

#[test]
fn undo_restores_every_block_exactly() {
    let configs = [
        (Policy::FU1, Options { commission_in_shares: true, ..Options::new(40, Dust::Burn, BankRep::RosterShares) }),
        (Policy::FU1, Options { commission_in_shares: true, total_frac_bits: 32, ..Options::new(40, Dust::Burn, BankRep::RosterShares) }),
        (Policy::FU1, Options { commission_in_shares: true, kinetic_idle: true, ..Options::new(40, Dust::Burn, BankRep::RosterShares) }),
        (
            Policy { bank_earns: BankEarns::Always, ..Policy::FU1 },
            Options { commission_in_shares: true, ..Options::new(40, Dust::Burn, BankRep::Shares) },
        ),
    ];
    let names = ["realistic", "churn", "hoppers", "roster-cycler", "slashes", "lone-dust-first", "drain-to-empty", "lump-payouts", "staking-days"];
    let mut rng = ChaCha20Rng::seed_from_u64(11);
    for spec in Spec::presets(0.3).into_iter().filter(|s| names.contains(&s.name)) {
        let blocks = spec.generate();
        for (policy, opts) in configs {
            let mut m = SharePool::new(policy, opts);
            m.enable_journal();
            let mut states: Vec<SharePool> = vec![m.clone()];
            let mut reorgs = 0;
            let mut max_bytes = 0;
            for (h, block) in blocks.iter().enumerate() {
                apply(&mut m, block);
                states.push(m.clone());
                max_bytes = max_bytes.max(m.journal_bytes());
                if rng.gen::<f64>() < 0.05 {
                    let d = rng.gen_range(1..=30).min(h + 1);
                    for _ in 0..d {
                        m.undo_block();
                    }
                    let back = states.len() - 1 - d;
                    assert!(m.same_state(&states[back]), "{}: undoing {d} blocks at height {h} does not restore the state", spec.name);
                    for (i, replay) in blocks[h + 1 - d..=h].iter().enumerate() {
                        apply(&mut m, replay);
                        assert!(m.same_state(&states[back + 1 + i]), "{}: replaying after a reorg at {h} diverges", spec.name);
                    }
                    reorgs += 1;
                }
            }
            println!("{}: {} reorgs, journal at most {} bytes over {} blocks", spec.name, reorgs, max_bytes, blocks.len());
        }
    }
}
