//! What the node relies on when it stores the share pool and derives its value pools from it.
//!
//! The run keeps a store the way the node does: after every block it writes only the rows
//! `take_changed` names. It checks at every block that
//! - the pool rebuilt from the store alone is the pool (and keeps agreeing over later blocks);
//! - each part of `pool_values` covers what every holder in it can read, and the parts together
//!   never exceed what went in less what came out, so the pool never mints;
//! and that both still hold across undone blocks and slashed banks.

use std::collections::{BTreeMap, BTreeSet};

use bond_accel::lifecycle::Unbonding;
use bond_accel::share_pool::{BlockRows, Bond, Fin, Options, PoolRow, SharePool};
use bond_accel::workload::{apply_action, resolve_conversions, Action, Block, Spec};
use bond_accel::Policy;
use rand::{RngExt, SeedableRng};
use rand_chacha::ChaCha20Rng;

const DEPTH: usize = usize::MAX;

#[derive(Clone, Default)]
struct Store {
    pool: Option<PoolRow<u32>>,
    bonds: BTreeMap<u32, Bond<u32>>,
    unbondings: BTreeMap<u32, Unbonding<u32>>,
    fins: BTreeMap<u32, Fin>,
}

impl Store {
    fn write(&mut self, m: &mut SharePool) {
        let (bonds, fins) = m.take_changed();
        for b in bonds {
            match m.bond_row(b) {
                Some(row) => self.bonds.insert(b, row),
                None => self.bonds.remove(&b),
            };
            match m.unbonding_row(b) {
                Some(row) => self.unbondings.insert(b, row),
                None => self.unbondings.remove(&b),
            };
        }
        for f in fins {
            match m.fin_row(f) {
                Some(row) => self.fins.insert(f, row),
                None => self.fins.remove(&f),
            };
        }
        self.pool = Some(m.pool_row());
    }

    /// Writes what one finalized block left, as the node's finalized state does.
    fn write_block(&mut self, rows: BlockRows<u32, u32>) {
        for (b, bond, unbonding) in rows.bonds {
            match bond {
                Some(row) => self.bonds.insert(b, row),
                None => self.bonds.remove(&b),
            };
            match unbonding {
                Some(row) => self.unbondings.insert(b, row),
                None => self.unbondings.remove(&b),
            };
        }
        for (f, fin) in rows.fins {
            match fin {
                Some(row) => self.fins.insert(f, row),
                None => self.fins.remove(&f),
            };
        }
        self.pool = Some(rows.pool);
    }

    fn load(&self, policy: Policy) -> SharePool {
        SharePool::from_rows(
            policy,
            Options::node(),
            self.pool.clone().expect("written"),
            self.bonds.iter().map(|(&b, &r)| (b, r)),
            self.fins.iter().map(|(&f, &r)| (f, r)),
            self.unbondings.iter().map(|(&b, &r)| (b, r)),
        )
    }
}

/// Value in and out, in whole zats, as the node's transactions and issuance move it, and the
/// bonds whose conversion the bank could not cover (the node would refuse that transaction), so
/// every later action on them is dropped too.
#[derive(Clone, Default)]
struct Flow {
    entered: u128,
    left: u128,
    refused: BTreeSet<u32>,
}

fn apply(m: &mut SharePool, block: &Block, flow: &mut Flow, slash_bank: Option<u32>) {
    m.begin_block(DEPTH);
    if let Some(f) = slash_bank {
        flow.left += m.burn_bank(f) as u128;
    }
    for a in &block.actions {
        if flow.refused.contains(&a.bond()) {
            continue;
        }
        if let Action::Convert { bond, finalizer, amount } = *a {
            if m.bank(finalizer) < amount {
                flow.refused.insert(bond);
                continue;
            }
        }
        match *a {
            Action::Create { amount, .. } => flow.entered += amount as u128,
            Action::Withdraw { bond } => flow.left += m.unbonding(bond).expect("withdraws an unbonding bond") as u128,
            Action::Burn { bond } => {
                flow.left += m.unbonding(bond).unwrap_or_else(|| m.value(bond)) as u128;
            }
            _ => {}
        }
        apply_action(m, a);
    }
    m.pay(block.pos_total);
    flow.entered += block.pos_total as u128;
}

fn check_values(m: &SharePool, store: &Store, flow: &Flow, at: &str) {
    let v = m.pool_values();
    let bonds: u128 = store.bonds.keys().map(|&b| m.value(b) as u128).sum();
    let banks: u128 = store.fins.keys().map(|&f| m.bank(f) as u128).sum();
    let unbonding: u128 = store.unbondings.values().map(|u| u.value as u128).sum();
    assert!(bonds <= v.delegated as u128, "{at}: bonds read {bonds}, the delegated pool holds {}", v.delegated);
    assert!(banks <= v.banks as u128, "{at}: banks read {banks}, the banks' pool holds {}", v.banks);
    assert_eq!(unbonding, v.unbonding as u128, "{at}: unbonding");
    let owed = v.delegated as u128 + v.banks as u128 + v.unbonding as u128;
    assert!(owed + flow.left <= flow.entered, "{at}: the pools hold {owed} and {} left, but only {} entered", flow.left, flow.entered);
    assert!(owed <= m.ledger().held, "{at}: the pools hold more than the ledger");
    // Reads from the stored rows alone agree with the pool's.
    let pool = store.pool.as_ref().expect("written");
    for (&b, row) in &store.bonds {
        assert_eq!(<SharePool>::value_from_rows(Options::node(), pool, row), m.value(b), "{at}: bond {b} read from its row");
    }
    for (&f, row) in &store.fins {
        assert_eq!(<SharePool>::bank_from_rows(Options::node(), pool, row), m.bank(f), "{at}: bank {f} read from its row");
        assert_eq!(<SharePool>::stake_from_rows(Options::node(), pool, row), m.stake(f), "{at}: stake {f} read from its row");
    }
}

fn run(spec: &Spec, slash_banks: bool, seed: u64) {
    let policy = Policy::NODE;
    let blocks = resolve_conversions(policy, &spec.generate(), 10);
    let mut rng = ChaCha20Rng::seed_from_u64(seed);
    let mut m = SharePool::new(policy, Options::node());
    m.enable_journal();
    let mut store = Store::default();
    let mut states: Vec<(SharePool, Store, Flow)> = vec![(m.clone(), Store::default(), Flow::default())];
    let mut flow = Flow::default();
    let mut shadow: Option<(SharePool, u32)> = None;
    let (mut slashes, mut reorgs, mut shadows, mut finalized) = (0, 0, 0, 0);
    // What a finalized state holds: written only from the rows each block left as it ages out.
    let mut final_store = Store::default();
    for (h, block) in blocks.iter().enumerate() {
        let slash = if slash_banks && rng.random::<f64>() < 0.02 {
            let banked: Vec<u32> = store.fins.keys().copied().filter(|&f| m.bank(f) > 0).collect();
            (!banked.is_empty()).then(|| banked[rng.random_range(0..banked.len())])
        } else {
            None
        };
        slashes += slash.is_some() as u32;
        apply(&mut m, block, &mut flow, slash);
        store.write(&mut m);
        let at = format!("{} block {h}", spec.name);
        assert!(store.load(policy).same_state(&m), "{at}: the stored rows do not rebuild the pool");
        check_values(&m, &store, &flow, &at);
        // A pool rebuilt from the store keeps agreeing with the live one over later blocks.
        if let Some((s, left)) = shadow.as_mut() {
            let mut same = states.last().expect("pushed every block").2.clone();
            apply(s, block, &mut same, slash);
            assert!(s.same_state(&m), "{at}: a pool rebuilt {} blocks ago diverges", 20 - *left);
            *left -= 1;
            if *left == 0 {
                shadows += 1;
                shadow = None;
            }
        } else if h % 50 == 7 {
            let mut s = store.load(policy);
            s.enable_journal();
            shadow = Some((s, 20));
        }
        states.push((m.clone(), store.clone(), flow.clone()));
        if rng.random::<f64>() < 0.03 {
            let d = rng.random_range(1..=20).min(h + 1);
            reorgs += 1;
            for _ in 0..d {
                m.undo_block();
            }
            let back = states.len() - 1 - d;
            let (ref then, ref then_store, ref then_flow) = states[back];
            assert!(m.same_state(then), "{at}: undoing {d} blocks does not restore the pool");
            store.write(&mut m);
            assert!(store.load(policy).same_state(&m), "{at}: the rows written after undoing {d} blocks do not rebuild the pool");
            assert_eq!(store.bonds, then_store.bonds, "{at}: bond rows after undoing {d} blocks");
            assert_eq!(store.fins, then_store.fins, "{at}: finalizer rows after undoing {d} blocks");
            flow = then_flow.clone();
            states.truncate(back + 1);
            shadow = None;
            // The undone blocks are replayed so the run keeps its length; slashes are not repeated.
            for replay in &blocks[h + 1 - d..=h] {
                apply(&mut m, replay, &mut flow, None);
                store.write(&mut m);
                states.push((m.clone(), store.clone(), flow.clone()));
            }
            check_values(&m, &store, &flow, &format!("{at}, after a reorg of {d}"));
        }
        if states.len() > 64 {
            // Older blocks are final: the rows the oldest left are written, and its undo record
            // goes, as the node does.
            final_store.write_block(m.oldest_block_rows());
            let left = &states[1].1;
            assert_eq!(final_store.pool, left.pool, "{at}: the finalized pool row");
            assert_eq!(final_store.bonds, left.bonds, "{at}: the finalized bond rows");
            assert_eq!(final_store.unbondings, left.unbondings, "{at}: the finalized unbonding rows");
            assert_eq!(final_store.fins, left.fins, "{at}: the finalized finalizer rows");
            finalized += 1;
            states.remove(0);
            m.forget_oldest_block();
        }
    }
    let (rows_b, rows_f) = (store.bonds.len() + store.unbondings.len(), store.fins.len());
    println!(
        "{}: {} blocks, {slashes} banks slashed, {} conversions refused, {reorgs} reorgs, {shadows} rebuilt pools run 20 blocks, {finalized} blocks finalized from their rows, {rows_b} bond and {rows_f} finalizer rows at the end",
        spec.name,
        blocks.len(),
        flow.refused.len()
    );
    if slash_banks {
        assert!(slashes > 0 || spec.name == "lone-dust-first", "{}: the run slashed no bank", spec.name);
    }
}

const NAMES: [&str; 9] =
    ["realistic", "churn", "hoppers", "roster-cycler", "slashes", "lone-dust-first", "drain-to-empty", "lump-payouts", "staking-days"];

#[test]
fn stored_rows_rebuild_the_pool_and_its_values_never_mint() {
    for spec in Spec::presets(0.3).into_iter().filter(|s| NAMES.contains(&s.name)) {
        run(&spec, true, 7);
    }
}

/// The same runs without slashed banks, so a failure above can be told apart from one in the
/// rest of the storage.
#[test]
fn stored_rows_rebuild_the_pool_and_its_values_never_mint_control() {
    for spec in Spec::presets(0.3).into_iter().filter(|s| NAMES.contains(&s.name)) {
        run(&spec, false, 7);
    }
}
