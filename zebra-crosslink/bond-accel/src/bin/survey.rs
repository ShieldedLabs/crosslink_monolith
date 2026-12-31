//! Runs every model that supports a policy over the preset workloads and prints one markdown
//! table per (workload, policy).
//!
//! `cargo run -p bond-accel --profile release-iter --bin survey -- [--scale F] [--only NAME]
//! [--policy NAME[,NAME]|all] [--set base|banks|protect|all] [--check-every N]`

use bond_accel::eager::Eager;
use bond_accel::f1::F1;
use bond_accel::fast_reference::FastReference;
use bond_accel::hybrid::Hybrid;
use bond_accel::index::Index;
use bond_accel::runner::{self, Report};
use bond_accel::share_pool::{BankRep, Options, SharePool};
use bond_accel::workload::Spec;
use bond_accel::{BankEarns, Commission, Dust, Model, Participation, Policy};

fn models(policy: Policy, set: &str) -> Vec<Box<dyn Model>> {
    let per_bond = policy.commission == Commission::PerBondToRosterTarget;
    let always = policy.bank_earns == BankEarns::Always;
    let mut m: Vec<Box<dyn Model>> = Vec::new();
    if matches!(set, "base" | "all") {
        m.push(Box::new(Eager::new(policy, Dust::ToBiggest)));
        m.push(Box::new(Eager::new(policy, Dust::Burn)));
        m.push(Box::new(Eager::new(policy, Dust::LargestRemainder)));
        if !per_bond {
            for (bits, dust) in [(0, Dust::ToPool), (24, Dust::ToPool), (24, Dust::Burn), (64, Dust::ToPool)] {
                m.push(Box::new(SharePool::new_simple(policy, dust, bits)));
            }
            if !always {
                for (bits, dust) in [(32, Dust::ToPool), (64, Dust::ToPool), (64, Dust::Burn)] {
                    m.push(Box::new(Index::new(policy, dust, bits)));
                }
            }
        }
    }
    if matches!(set, "base" | "hybrid" | "all") && per_bond {
        if set == "hybrid" {
            m.push(Box::new(Eager::new(policy, Dust::ToBiggest)));
            m.push(Box::new(Eager::new(policy, Dust::Burn)));
        }
        for (bits, dust) in [(24, Dust::Burn), (40, Dust::Burn), (40, Dust::ToPool)] {
            m.push(Box::new(Hybrid::new(policy, dust, bits)));
        }
    }
    if matches!(set, "banks" | "all") && !per_bond {
        m.push(Box::new(Eager::new(policy, Dust::ToBiggest)));
        let reps: &[BankRep] = if always { &[BankRep::Shares] } else { &[BankRep::Zats, BankRep::RosterShares] };
        for &banks in reps {
            for dust in [Dust::ToPool, Dust::Burn] {
                m.push(Box::new(SharePool::new(policy, Options::new(24, dust, banks))));
                if banks != BankRep::Zats {
                    m.push(Box::new(SharePool::new(policy, Options { commission_in_shares: true, ..Options::new(24, dust, banks) })));
                }
            }
        }
    }
    if set == "cycler" && !per_bond {
        m.push(Box::new(Eager::new(policy, Dust::ToBiggest)));
        let banks = if always { BankRep::Shares } else { BankRep::RosterShares };
        m.push(Box::new(SharePool::new(policy, Options { commission_in_shares: true, ..Options::new(40, Dust::Burn, banks) })));
        if policy.idle_bank_counts && !always {
            m.push(Box::new(SharePool::new(policy, Options::new(40, Dust::Burn, BankRep::Zats))));
        }
    }
    if set == "frac" && !per_bond {
        let banks = if always { BankRep::Shares } else { BankRep::RosterShares };
        for frac in [0, 16, 32] {
            m.push(Box::new(SharePool::new(
                policy,
                Options { commission_in_shares: true, total_frac_bits: frac, ..Options::new(40, Dust::Burn, banks) },
            )));
        }
    }
    if set == "participation" {
        let cis = |o: Options| Options { commission_in_shares: true, ..o };
        let forfeit = policy.participation == Participation::ForfeitNonSigners;
        m.push(Box::new(Eager::new(policy, Dust::ToBiggest)));
        m.push(Box::new(Eager::new(policy, Dust::Burn)));
        if per_bond || (forfeit && !always) {
            m.push(Box::new(Hybrid::new(policy, Dust::Burn, 40)));
            m.push(Box::new(Hybrid::new(policy, Dust::Burn, 40).with_pool_frac(32)));
        }
        if !per_bond && !forfeit {
            let banks = if always { BankRep::Shares } else { BankRep::RosterShares };
            m.push(Box::new(SharePool::new(policy, Options { kinetic_idle: !always, ..cis(Options::new(40, Dust::Burn, banks)) })));
        }
    }
    if set == "variable" {
        let cis = |o: Options| Options { commission_in_shares: true, ..o };
        if policy.compound_period.is_some() {
            m.push(Box::new(F1::new(policy)));
        } else if per_bond {
            m.push(Box::new(Eager::new(policy, Dust::ToBiggest)));
            m.push(Box::new(Hybrid::new(policy, Dust::Burn, 40)));
        } else if always {
            m.push(Box::new(Eager::new(policy, Dust::ToBiggest)));
            m.push(Box::new(SharePool::new(policy, cis(Options::new(40, Dust::Burn, BankRep::Shares)))));
            m.push(Box::new(SharePool::new(policy, Options { total_frac_bits: 32, ..cis(Options::new(64, Dust::Burn, BankRep::Shares)) })));
        } else {
            m.push(Box::new(Eager::new(policy, Dust::ToBiggest)));
            m.push(Box::new(SharePool::new(policy, Options { kinetic_idle: true, ..cis(Options::new(40, Dust::Burn, BankRep::RosterShares)) })));
            m.push(Box::new(SharePool::new(policy, Options { kinetic_idle: true, total_frac_bits: 32, ..cis(Options::new(64, Dust::Burn, BankRep::RosterShares)) })));
            m.push(Box::new(Index::new(policy, Dust::Burn, 64)));
        }
    }
    if set == "kinetic" && !per_bond && policy.bank_earns == BankEarns::RosterOnly {
        for kinetic in [false, true] {
            m.push(Box::new(SharePool::new(
                policy,
                Options { commission_in_shares: true, kinetic_idle: kinetic, ..Options::new(40, Dust::Burn, BankRep::RosterShares) },
            )));
        }
    }
    if set == "period" && !per_bond && policy.compound_period.is_some() {
        m.push(Box::new(F1::new(policy)));
    }
    if set == "long" && !per_bond {
        let banks = if always { BankRep::Shares } else { BankRep::RosterShares };
        m.push(Box::new(Eager::new(policy, Dust::ToBiggest)));
        for bits in [24, 40, 48, 56, 64] {
            m.push(Box::new(SharePool::new(policy, Options { commission_in_shares: true, ..Options::new(bits, Dust::Burn, banks) })));
        }
        for bits in [40, 64] {
            m.push(Box::new(SharePool::new(
                policy,
                Options { commission_in_shares: true, total_frac_bits: 32, ..Options::new(bits, Dust::Burn, banks) },
            )));
        }
        for (bits, rescale) in [(24, 8), (40, 8)] {
            m.push(Box::new(SharePool::new(
                policy,
                Options { commission_in_shares: true, total_frac_bits: 32, rescale_bits: rescale, ..Options::new(bits, Dust::Burn, banks) },
            )));
        }
        if !always {
            m.push(Box::new(Index::new(policy, Dust::Burn, 64)));
        }
    }
    if matches!(set, "protect" | "all") && !per_bond {
        m.push(Box::new(Eager::new(policy, Dust::Burn)));
        let banks = if always { BankRep::Shares } else { BankRep::RosterShares };
        for bits in [0, 24, 40, 64] {
            m.push(Box::new(SharePool::new(policy, Options { commission_in_shares: true, ..Options::new(bits, Dust::Burn, banks) })));
        }
        for bits in [0, 24] {
            m.push(Box::new(SharePool::new(
                policy,
                Options { commission_in_shares: true, virtual_offset: true, ..Options::new(bits, Dust::Burn, banks) },
            )));
        }
    }
    m
}

fn policies(which: &str) -> Vec<Policy> {
    let always = Policy { bank_earns: BankEarns::Always, ..Policy::NODE };
    // About 1e-5 per block: far above any realistic staking rate, far below a lone dust bond's.
    let cap = Some((1, 100_000));
    let all = [
        ("node", Policy::NODE),
        ("banks-always", always),
        ("equal", Policy { commission: Commission::RosterEqual, ..Policy::NODE }),
        ("per-bond", Policy::PER_BOND),
        ("node-cap", Policy { rate_cap: cap, ..Policy::NODE }),
        ("always-cap", Policy { rate_cap: cap, ..always }),
        ("node-min", Policy { min_stake: Some(100_000_000), ..Policy::NODE }),
        ("node-idle-uncounted", Policy { idle_bank_counts: false, ..Policy::NODE }),
        ("always-period100", Policy { compound_period: Some(100), ..always }),
        ("node-signers", Policy { participation: Participation::CommissionToSigners, ..Policy::NODE }),
        ("always-signers", Policy { participation: Participation::CommissionToSigners, ..always }),
        ("node-forfeit", Policy { participation: Participation::ForfeitNonSigners, ..Policy::NODE }),
        ("per-bond-signers", Policy { participation: Participation::CommissionToSigners, ..Policy::PER_BOND }),
        ("per-bond-forfeit", Policy { participation: Participation::ForfeitNonSigners, ..Policy::PER_BOND }),
        ("always-period10", Policy { compound_period: Some(10), ..always }),
    ];
    all.into_iter().filter(|(n, _)| which == "all" || which.split(',').any(|w| w == *n)).map(|(_, p)| p).collect()
}

fn row(r: &Report) -> String {
    if let Some(f) = &r.failure {
        if r.checkpoints == 0 {
            return format!("| {} | ABORTED: {} |||||||||||", r.model, f.replace('|', "/"));
        }
    }
    let mut flag = r.failure.as_ref().map_or(String::new(), |f| format!(" ⚠ {}", f.replace('|', "/")));
    if !r.counters.is_empty() {
        flag += &format!(" ({})", r.counters);
    }
    format!(
        "| {}{} | {:.2} | {:.2} | {:.3} | {:+.0} | {} | {:.2} | {} | {} | {}/{}/{} | {} | {:.0} | {} | {:.1} |",
        r.model,
        flag,
        r.bonds.max_over,
        r.bonds.max_under,
        r.bonds.mean_abs(),
        r.bonds.sum,
        r.starved,
        r.banks.max_under.max(r.banks.max_over),
        r.conservation_breaks,
        r.overdrawn,
        r.roster_material,
        r.roster_mismatches,
        r.checkpoints,
        r.burned,
        r.pay_work_per_block,
        r.wide_ops,
        r.millis,
    )
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let scale: f64 = arg("--scale").map_or(1.0, |s| s.parse().expect("--scale takes a number"));
    let only = arg("--only");
    let which = arg("--policy").unwrap_or_else(|| "node,banks-always,equal,per-bond".into());
    let check_every: u32 = arg("--check-every").map_or(50, |s| s.parse().expect("--check-every takes a number"));
    let set = arg("--set").unwrap_or_else(|| "base".into());

    let long: Option<u32> = arg("--long").map(|s| s.parse().expect("--long takes a block count"));
    let specs = match long {
        Some(blocks) => Spec::long_presets(blocks),
        None => Spec::presets(scale),
    };
    let set = if long.is_some() { "long".to_string() } else { set };
    let check_every = long.map_or(check_every, |b| (b / 20).max(1));
    for spec in specs {
        if only.as_deref().is_some_and(|o| !o.split(',').any(|o| o == spec.name)) {
            continue;
        }
        let blocks = spec.generate();
        let actions: usize = blocks.iter().map(|b| b.actions.len()).sum();
        for policy in policies(&which) {
            let trace = if long.is_some() {
                runner::trace_with(&mut FastReference::new(policy), &blocks, check_every)
            } else {
                runner::trace(policy, &blocks, check_every)
            };
            println!("\n### {} — {} ({} blocks, {} actions)\n", spec.name, policy.label(), blocks.len(), actions);
            println!("| model | max over | max under | mean abs | Σ err | starved | bank err | cons. breaks | overdrawn | roster material/raw/checks | burned | work/blk | wide | ms |");
            println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
            for mut m in models(policy, &set) {
                println!("{}", row(&runner::run(m.as_mut(), &blocks, &trace, policy.roster_n)));
            }
        }
    }
}
