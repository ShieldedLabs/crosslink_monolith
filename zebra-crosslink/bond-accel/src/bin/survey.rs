//! Runs every model that supports a policy over the preset workloads and prints one markdown
//! table per (workload, policy).
//!
//! `cargo run -p bond-accel --profile release-iter --bin survey -- [--scale F] [--only NAME]
//! [--policy fu1|banks-always|equal|legacy|all] [--check-every N]`

use bond_accel::eager::Eager;
use bond_accel::index::Index;
use bond_accel::runner::{self, Report};
use bond_accel::share_pool::SharePool;
use bond_accel::workload::Spec;
use bond_accel::{BankEarns, Commission, Dust, Model, Policy};

fn models(policy: Policy) -> Vec<Box<dyn Model>> {
    let mut m: Vec<Box<dyn Model>> = vec![
        Box::new(Eager::new(policy, Dust::ToBiggest)),
        Box::new(Eager::new(policy, Dust::Burn)),
        Box::new(Eager::new(policy, Dust::LargestRemainder)),
    ];
    if policy.commission != Commission::PerBondToRosterTarget {
        for (bits, dust) in [(0, Dust::ToPool), (24, Dust::ToPool), (24, Dust::Burn), (64, Dust::ToPool)] {
            m.push(Box::new(SharePool::new(policy, dust, bits)));
        }
        if policy.bank_earns != BankEarns::Always {
            for (bits, dust) in [(32, Dust::ToPool), (64, Dust::ToPool), (64, Dust::Burn)] {
                m.push(Box::new(Index::new(policy, dust, bits)));
            }
        }
    }
    m
}

fn policies(which: &str) -> Vec<Policy> {
    let all = [
        ("fu1", Policy::FU1),
        ("banks-always", Policy { bank_earns: BankEarns::Always, ..Policy::FU1 }),
        ("equal", Policy { commission: Commission::RosterEqual, ..Policy::FU1 }),
        ("legacy", Policy::LEGACY),
    ];
    all.into_iter().filter(|(n, _)| which == "all" || which == *n).map(|(_, p)| p).collect()
}

fn row(r: &Report) -> String {
    if let Some(f) = &r.failure {
        if r.checkpoints == 0 {
            return format!("| {} | ABORTED: {} |||||||||||", r.model, f.replace('|', "/"));
        }
    }
    let flag = r.failure.as_ref().map_or(String::new(), |f| format!(" ⚠ {}", f.replace('|', "/")));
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
    let which = arg("--policy").unwrap_or_else(|| "all".into());
    let check_every: u32 = arg("--check-every").map_or(50, |s| s.parse().expect("--check-every takes a number"));

    for spec in Spec::presets(scale) {
        if only.as_deref().is_some_and(|o| o != spec.name) {
            continue;
        }
        let blocks = spec.generate();
        let actions: usize = blocks.iter().map(|b| b.actions.len()).sum();
        for policy in policies(&which) {
            let trace = runner::trace(policy, &blocks, check_every);
            println!("\n### {} — {} ({} blocks, {} actions)\n", spec.name, policy.label(), blocks.len(), actions);
            println!("| model | max over | max under | mean abs | Σ err | starved | bank err | cons. breaks | overdrawn | roster material/raw/checks | burned | work/blk | wide | ms |");
            println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
            for mut m in models(policy) {
                println!("{}", row(&runner::run(m.as_mut(), &blocks, &trace, policy.roster_n)));
            }
        }
    }
}
