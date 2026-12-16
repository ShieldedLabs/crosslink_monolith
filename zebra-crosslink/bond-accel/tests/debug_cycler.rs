//! Diagnostic, not a check: runs the share pool beside the reference on the roster-cycler
//! preset and prints the cycler bond's error whenever it moves. `cargo test --test
//! debug_cycler -- --ignored --nocapture`.

use bond_accel::reference::{Ideal, Reference};
use bond_accel::share_pool::{BankRep, Options, SharePool};
use bond_accel::workload::{Action, Spec};
use bond_accel::{BankEarns, Dust, Policy};

#[test]
#[ignore]
fn cycler_error_trace() {
    let policy = Policy { bank_earns: BankEarns::Always, ..Policy::FU1 };
    let spec = Spec::presets(0.3).into_iter().find(|s| s.name == "roster-cycler").expect("preset exists");
    let mut r = Reference::new(policy);
    let mut m = SharePool::new(policy, Options { commission_in_shares: true, ..Options::new(40, Dust::Burn, BankRep::Shares) });
    let mut last = 0.0f64;
    for (h, block) in spec.generate().iter().enumerate() {
        for a in &block.actions {
            match *a {
                Action::Create { bond, amount, finalizer } => {
                    r.create(bond, amount, finalizer);
                    m.create(bond, amount, finalizer);
                }
                Action::Retarget { bond, to } => {
                    r.retarget(bond, to);
                    m.retarget(bond, to);
                }
                Action::Unbond { bond } | Action::Burn { bond } => {
                    r.remove(bond);
                    m.unbond(bond);
                }
                _ => unreachable!("the roster-cycler preset neither withdraws nor converts"),
            }
        }
        let (rr, mr) = (r.roster(), m.roster(policy.roster_n));
        r.pay(block.pos_total);
        m.pay(block.pos_total);
        if h >= 1 {
            let e = r.value(u32::MAX).error_of(m.value(u32::MAX));
            if (e - last).abs() > 0.5 {
                let ref_bonds: f64 = r.bond_ids().iter().map(|&b| { let x = r.value(b); x.whole as f64 + x.frac }).sum();
                let ref_banks: f64 = r.finalizer_ids().iter().map(|&f| { let x = r.bank(f); x.whole as f64 + x.frac }).sum();
                let model_banks: f64 = r.finalizer_ids().iter().map(|&f| m.bank(f) as f64).sum();
                let model_bonds: f64 = r.bond_ids().iter().map(|&b| m.value(b) as f64).sum();
                println!(
                    "block {h}: cycler error {e:.2} (was {last:.2}); rosters equal: {}; bonds Δ {:.2}, banks Δ {:.2}, held−ref {:.2}",
                    rr == mr,
                    model_bonds - ref_bonds,
                    model_banks - ref_banks,
                    m.ledger().held as f64 - ref_bonds - ref_banks
                );
                if rr != mr {
                    println!("  reference {rr:?}\n  model     {mr:?}");
                }
                last = e;
            }
        }
    }
}
