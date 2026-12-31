//! The fast reference agrees with the brute-force one on every preset and every policy it
//! accepts: every bond as it leaves and at the end, every bank, and every checkpoint roster.

use bond_accel::fast_reference::FastReference;
use bond_accel::reference::Reference;
use bond_accel::runner::{compare, trace_with};
use bond_accel::workload::Spec;
use bond_accel::{BankEarns, Commission, Policy};

#[test]
fn fast_reference_matches_brute_force() {
    let policies = [
        Policy::NODE,
        Policy { bank_earns: BankEarns::Always, ..Policy::NODE },
        Policy { bank_earns: BankEarns::Never, ..Policy::NODE },
        Policy { commission: Commission::RosterEqual, ..Policy::NODE },
        Policy { rate_cap: Some((1, 100_000)), ..Policy::NODE },
        Policy { min_stake: Some(100_000_000), ..Policy::NODE },
        Policy { idle_bank_counts: false, ..Policy::NODE },
        Policy { participation: bond_accel::Participation::CommissionToSigners, ..Policy::NODE },
    ];
    for spec in Spec::presets(0.1) {
        let blocks = spec.generate();
        for policy in policies {
            let brute = trace_with(&mut Reference::new(policy), &blocks, 10);
            let fast = trace_with(&mut FastReference::new(policy), &blocks, 10);
            let (worst, rosters) = compare(&brute, &fast);
            assert!(worst < 1e-6, "{} under {}: the references differ by {worst} zats", spec.name, policy.label());
            assert_eq!(rosters, 0, "{} under {}: the references' rosters differ", spec.name, policy.label());
        }
    }
}
