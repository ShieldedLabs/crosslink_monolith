//! How far compounding once per staking period moves bond values from compounding every block,
//! as a rule change rather than a structure. Both runs use the exact fast reference over the
//! same blocks; the second pays each period's PoS total in one lump at the period's end.
//!
//! `cargo run -p bond-accel --profile release-iter --bin cadence -- [--blocks N] [--period P]`

use bond_accel::fast_reference::FastReference;
use bond_accel::reference::Reference;
use bond_accel::runner::{compare, compare_relative, trace_with};
use bond_accel::workload::{Block, Spec};
use bond_accel::{BankEarns, Policy};

fn lumped(blocks: &[Block], period: u32) -> Vec<Block> {
    let mut pot = 0u64;
    blocks
        .iter()
        .enumerate()
        .map(|(h, b)| {
            pot += b.pos_total;
            let pos_total = if (h as u32 + 1) % period == 0 { std::mem::take(&mut pot) } else { 0 };
            Block { actions: b.actions.clone(), pos_total, gated: b.gated, absence: b.absence }
        })
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let blocks: u32 = arg("--blocks").map_or(200_000, |s| s.parse().expect("a number"));
    let period: u32 = arg("--period").map_or(24_192, |s| s.parse().expect("a number"));
    let weighted = args.iter().any(|a| a == "--time-weighted");
    println!("| preset | actions | policy | rule | worst difference, zats | worst relative | at a bond of, zats | roster diffs |");
    println!("|---|---|---|---|---|---|---|---|");
    for base in Spec::long_presets(blocks) {
        for quantized in [false, true] {
            let spec = Spec { staking_days: quantized.then_some((period, period / 7)), ..base.clone() };
            let per_block = spec.generate();
            let per_period = lumped(&per_block, period);
            for (name, policy) in [("node", Policy::NODE), ("banks-always", Policy { bank_earns: BankEarns::Always, ..Policy::NODE })] {
                let check = (blocks / 20).max(1);
                let b = trace_with(&mut FastReference::new(policy), &per_block, check);
                let a = if weighted {
                    // Time-weighted: every bond earns for the blocks it was present, compounding at period ends.
                    trace_with(&mut Reference::new(Policy { compound_period: Some(period), ..policy }), &per_block, check)
                } else {
                    trace_with(&mut FastReference::new(policy), &per_period, check)
                };
                let (abs, rosters) = compare(&a, &b);
                let (rel, at) = compare_relative(&a, &b);
                println!(
                    "| {} | {} | {name} | {} | {abs:.0} | {rel:.2e} | {at:.0} | {rosters} |",
                    spec.name,
                    if quantized { "staking days" } else { "any block" },
                    if weighted { "compound per period, time-weighted" } else { "lump per period" }
                );
            }
        }
    }
}
