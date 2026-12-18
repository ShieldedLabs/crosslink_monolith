//! The design decisions the proof of concept runs with, one unit constant each, named at every
//! site that enacts it with `let () = DECISION_…;`. `git grep -n "let () = DECISION_"` shows where
//! each choice lives in code. Each is **decided** (settled by the user) or **pencilled** (the
//! measured best guess, still open); each names the alternatives and the option that selects them,
//! so a pencilled choice can be swapped without rewriting the pool.
//!
//! The register (`~/share/bond-accel/decisions.md`) carries the evidence and dates for each; the
//! test `register_matches` checks the two name sets agree when the register is present.
//! [`crate::share_pool::Options::pencilled`] is every pencilled choice at once.

/// **Decided (2026-11-30): rewards compound every block.** Each block's reward joins the pool
/// total, so a bond's next reward is on its grown value. Alternative: compound once per period
/// with an additive accumulator (`f1::F1`); out because it costs O(bonds) per period, starves
/// small bonds, and changes outcomes in a lone phase.
pub const DECISION_COMPOUND_EVERY_BLOCK: () = ();

/// **Pencilled: today's bank rule, kept exactly.** Roster banks earn at the bond rate as pool
/// shares; a bank whose finalizer leaves the roster becomes idle zats that still count toward its
/// stake; a kinetic tournament finds idle banks that can reach the roster without scanning them.
/// `BankRep::RosterShares` with `kinetic_idle`. Alternatives: every bank earns
/// (`BankRep::Shares`, ranking by shares alone, simplest and cheapest); idle banks do not count
/// (`Policy::idle_bank_counts = false`, no tournament needed). Chosen as the one that changes no
/// rule; the tournament costs up to about 1.7× wall time on retarget-heavy runs.
pub const DECISION_BANK_RULE_TODAYS: () = ();

/// **Pencilled: share scale k = 40 with rescaling Δ = 8.** A share is minted at 2^-40 zats and
/// never worth more than 2^-32 zats: once it is, every count is multiplied by 2^8, lazily.
/// `Options { share_bits: 40, rescale_bits: 8 }`. Alternatives: k = 64 without rescaling (lone
/// starts still needed 56–64 bits, and the ratchet defeats any k); a per-block rate cap or
/// minimum stake (rule changes). With rescaling, k − Δ alone sets a mint's precision.
pub const DECISION_SHARE_SCALE_K40_RESCALE8: () = ();

/// **Pencilled: the pool total in fixed point with 32 fractional bits, banks included.**
/// A settlement removes its exact value, pays whole zats and burns the fraction; an idle bank
/// keeps its fraction, and banks held beside the pool take commission in the same fixed point
/// (so a dust bank's conversion the exact rule allows stays covered). `Options { total_frac_bits: 32 }`. Alternatives: an integer total, where
/// each settlement's fraction stays with the remaining holders (bonds up to +368 zats over); 40
/// bits (more headroom used, no measured gain).
pub const DECISION_TOTAL_FIXED_POINT_32: () = ();

/// **Pencilled: dust is burned.** What a division leaves over, a settlement's fraction and a
/// remnant with no holder left are burned, not handed to the biggest staker. `Dust::Burn`.
/// Alternatives: dust to the pool (`Dust::ToPool`, favours remaining holders); to the biggest
/// staker (today's node, unbounded overpayment of one holder). Burning keeps every bond within
/// (−1, 0] zats of the exact rule.
pub const DECISION_DUST_BURNED: () = ();

/// **Pencilled: commission is minted straight into roster banks' shares, weighted by integer
/// stake.** `floor(w · fp · S / (W · T))` shares per roster finalizer, with `w` its integer stake.
/// `Options { commission_in_shares: true }`. Alternatives: credit whole zats (`BankRep::Zats`,
/// a floor per bank per block); weight by share count, counted after banks convert (a rule
/// change, `Options::roster_index`), which lets one multiplicative roster index replace the N
/// bank writes a block: measured (round 9), one state write on a quiet block instead of N + 1,
/// the same error bounds against its own rule, about 10 to 30% more time in memory at N = 100
/// (within run-to-run noise at N = 12), and banks up to
/// 1,278 zats apart from today's rule on `dust-flood` (0 to 16 on the other presets). The choice
/// between the two is a decision for the user.
pub const DECISION_COMMISSION_IN_SHARES_BY_INTEGER_STAKE: () = ();

/// **Pencilled: a deposit rounds in the pool's favour.** A mint gets `floor(a · S / T)` shares,
/// so a fresh deposit into a pool with value reads and unbonds one zat short, and a 1-zat bond
/// counts as stake 0 (`tests/deposit_readback.rs`). Alternatives: a per-holder rounding credit
/// (a bond records what its mint withheld and a read adds it back); a ceiling mint funded from
/// burned fractions. Kept because it changes no rounding rule; it is a decision for the user.
pub const DECISION_DEPOSIT_ROUNDS_TO_POOL: () = ();

/// **Pencilled: a bank-to-bond conversion moves `ceil(a · S / T)` of the bank's shares.** The new
/// bond reads exactly `a` (given `share_bits − rescale_bits ≥ total_frac_bits`, so one share is
/// worth at most one fixed-point unit, as the pencilled options have), the bank pays at most one
/// share (2^-32 zats) extra, the finalizer's
/// share count and stake do not change, and nothing is minted or burned. An idle bank (zats)
/// pays `a` and the bond is minted as a deposit. Alternatives: move `floor(a · S / T)` shares
/// (the bond reads `a − 1`, like a deposit); settle the bank to zats and mint (two roundings, and
/// a burned fraction). Coverage is the node's check, `a <= bank`, made by the caller.
pub const DECISION_CONVERSION_MOVES_CEIL_SHARES: () = ();

/// **Pencilled: unbonding fixes the value in whole zats.** At unbond the bond is settled (whole
/// zats paid into the unbonding record, the fraction burned) and leaves the pool; withdrawal pays
/// the record; a slash burns it. Alternatives: keep the shares until withdrawal with the price
/// frozen per bond (needs a per-bond price, and the shares would dilute nobody yet still sit in
/// `S`); settle at withdrawal (the value would keep earning, against the node's rule).
pub const DECISION_UNBOND_FIXES_WHOLE_ZATS: () = ();

/// **Pencilled: keys are generic, ordered as the node orders them.** The pool takes the node's
/// `BondKey` and `PubKeyID` (or the workload's `u32`s) as type parameters, and every tie-break
/// uses their `Ord`. Alternatives: intern keys to dense `u32` ids (breaks the tie-break order
/// unless ids follow key order, which arrivals do not); fix the types to `[u8; 32]` (ties the
/// crate to one encoding).
pub const DECISION_KEYS_GENERIC_IN_NODE_ORDER: () = ();

/// **Pencilled: history keeps a roster only when it changes, and names its members by index.**
/// A roster at a height is identified by its members' indices in the sorted roster, so the
/// history stores each distinct roster once and per-height facts can name a member by a small
/// index instead of a 32-byte key. Alternative: store the roster every block (4 + 32·N bytes a
/// block, about 3.2 KB at N = 100). Suggested by the user, 2026-12-16.
pub const DECISION_HISTORY_ROSTER_ON_CHANGE_BY_INDEX: () = ();

/// **Pencilled: a remnant with no holder left is burned.** When the last share leaves, any value
/// still in the total (fractions, dust) is burned, and the next mint starts the price afresh.
/// Alternative: keep it for the next depositor (a windfall to whoever bonds first).
pub const DECISION_REMNANT_BURNED: () = ();

/// Every decision's name, for the register check.
pub const NAMES: &[&str] = &[
    "DECISION_COMPOUND_EVERY_BLOCK",
    "DECISION_BANK_RULE_TODAYS",
    "DECISION_SHARE_SCALE_K40_RESCALE8",
    "DECISION_TOTAL_FIXED_POINT_32",
    "DECISION_DUST_BURNED",
    "DECISION_COMMISSION_IN_SHARES_BY_INTEGER_STAKE",
    "DECISION_DEPOSIT_ROUNDS_TO_POOL",
    "DECISION_CONVERSION_MOVES_CEIL_SHARES",
    "DECISION_UNBOND_FIXES_WHOLE_ZATS",
    "DECISION_KEYS_GENERIC_IN_NODE_ORDER",
    "DECISION_HISTORY_ROSTER_ON_CHANGE_BY_INDEX",
    "DECISION_REMNANT_BURNED",
];

#[cfg(test)]
mod tests {
    /// The register's `## DECISION_…` headings are exactly [`super::NAMES`]. Skipped where the
    /// register is not present (it lives outside the repository).
    #[test]
    fn register_matches() {
        let Some(home) = std::env::var_os("HOME") else { return };
        let path = std::path::Path::new(&home).join("share/bond-accel/decisions.md");
        let Ok(text) = std::fs::read_to_string(&path) else {
            eprintln!("skipped: no register at {}", path.display());
            return;
        };
        let mut in_register: Vec<&str> = text.lines().filter_map(|l| l.strip_prefix("## ")).filter(|h| h.starts_with("DECISION_")).map(str::trim).collect();
        let mut in_code: Vec<&str> = super::NAMES.to_vec();
        in_register.sort();
        in_code.sort();
        assert_eq!(in_register, in_code, "the register at {} and decisions.rs name different decisions", path.display());
    }

    /// Every decision is enacted somewhere: its name appears in a `let () = …;` outside this file.
    #[test]
    fn every_decision_is_enacted() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
        let mut code = String::new();
        for entry in std::fs::read_dir(dir).expect("src exists") {
            let path = entry.expect("readable").path();
            if path.file_name().is_some_and(|n| n != "decisions.rs") && path.extension().is_some_and(|e| e == "rs") {
                code += &std::fs::read_to_string(&path).expect("readable");
            }
        }
        for name in super::NAMES {
            assert!(code.contains(&format!("let () = {name};")), "{name} is never enacted with `let () = {name};`");
        }
    }
}
