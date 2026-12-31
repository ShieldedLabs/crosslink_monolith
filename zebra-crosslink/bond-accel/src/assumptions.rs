//! The assumptions models rely on, one unit constant each, named at every site that relies on
//! it with `let () = ASSUME_…;`. `git grep -n "let () = ASSUME_"` is the reliance matrix. The
//! register (`~/share/bond-accel/assumptions.md`) carries status and sources for each; the test
//! `register_matches` checks the two name sets agree when the register is present.

/// Assumption: the PoS total paid in a block is a function of height and chain-level events
/// only (subsidy, a payout gate, burning when nothing is staked), never of individual bonds.
/// Lets a pool's total advance by one addition per block.
pub const ASSUME_POS_TOTAL_INDEPENDENT_OF_BONDS: () = ();

/// Assumption: within a block every earning unit of bond stake earns the same fraction of its
/// value, whatever its finalizer, size or age. Lets one global pool or index serve every bond.
pub const ASSUME_UNIFORM_RATE_ACROSS_BONDS: () = ();

/// Assumption (weaker fallback): rates may differ by finalizer or roster membership, but not by
/// bond. Lets a pool per finalizer serve its bonds; per-block work must then touch only the
/// roster's pools, since finalizers are uncapped.
pub const ASSUME_RATE_DEPENDS_ONLY_ON_FINALIZER: () = ();

/// Assumption: a bond's stake changes only through rewards and whole-bond actions (create,
/// redelegate, unbond, withdraw, burn): no top-up, split or partial unbond. Lets a bond's share
/// count stay constant between actions.
pub const ASSUME_BOND_PRINCIPAL_FIXED_BETWEEN_ACTIONS: () = ();

/// Assumption: rewards add to a bond's stake (and its finalizer's voting power) and leave only
/// with the bond. Makes the structure a multiplicative index or share pool, not an additive
/// reward-per-unit accumulator.
pub const ASSUME_REWARDS_COMPOUND_INTO_STAKE: () = ();

/// Assumption (design change, allowed 2026-11-26): a bond's value is rounded down once, when it
/// is read, with no per-block per-bond floor; leftover zats stay in the pool or are burned, and
/// no longer go to the biggest staker.
pub const ASSUME_ROUNDING_AT_SETTLEMENT: () = ();

/// Assumption (small design change): every non-empty bank earns at the bond rate, off the
/// roster as well as on it, held as pool shares with commission minted as new shares. The node
/// already counts every bank toward stake and pays roster banks at the bond rate; this adds
/// off-roster banks. Makes rank by shares equal rank by stake for every finalizer, so one
/// ordered index serves the roster and its vacancies.
pub const ASSUME_BANK_IS_VIRTUAL_BOND: () = ();

/// Assumption (candidate design change): an idle bank, one whose finalizer was not on the
/// previous block's roster, does not count toward that finalizer's stake. It keeps its value and
/// can be converted into a bond. Ranking is then pure shares, so the sorted index is the whole
/// ranking and a finalizer cycled off the roster costs nothing per block.
pub const ASSUME_IDLE_BANK_EXCLUDED_FROM_STAKE: () = ();

/// Assumption: the active roster has at most N members, a small fixed constant, so per-block
/// commission work is O(N). Total finalizers are not capped.
pub const ASSUME_ROSTER_BOUNDED: () = ();

/// Assumption: an unbonding bond stops earning and its value is fixed at the unbond height;
/// the withdrawal must match it exactly. Lets a bond settle once and leave the pool.
pub const ASSUME_VALUE_FIXED_AT_UNBOND: () = ();

/// Assumption: a slash burns whole bonds, never part of one. Lets a burn settle and remove a
/// bond like an unbond.
pub const ASSUME_SLASH_BURNS_WHOLE_BONDS: () = ();

/// Assumption: non-finalized depth is at most `MAX_BLOCK_REORG_HEIGHT` (1000). Bounds undo logs.
pub const ASSUME_REORG_DEPTH_BOUNDED: () = ();

/// Assumption: every pool total, bond value and reward total (a block's, a period's, all time's)
/// is at most MAX_MONEY (2.1e15 < 2^51 zats), since no more is ever issued. Bounds the bits
/// shares, accumulators and products need; the models size them for 16 × MAX_MONEY (< 2^55).
pub const ASSUME_VALUES_WITHIN_MAX_MONEY: () = ();

/// Assumption: no age multipliers or denomination-dependent rates; a bond's size scales its
/// reward and never its rate. Lets bonds share pools, and bucketing by denomination.
pub const ASSUME_RATE_INDEPENDENT_OF_BOND_AGE_AND_SIZE: () = ();

/// Every assumption's name, for the register check.
pub const NAMES: &[&str] = &[
    "ASSUME_POS_TOTAL_INDEPENDENT_OF_BONDS",
    "ASSUME_UNIFORM_RATE_ACROSS_BONDS",
    "ASSUME_RATE_DEPENDS_ONLY_ON_FINALIZER",
    "ASSUME_BOND_PRINCIPAL_FIXED_BETWEEN_ACTIONS",
    "ASSUME_REWARDS_COMPOUND_INTO_STAKE",
    "ASSUME_ROUNDING_AT_SETTLEMENT",
    "ASSUME_BANK_IS_VIRTUAL_BOND",
    "ASSUME_IDLE_BANK_EXCLUDED_FROM_STAKE",
    "ASSUME_ROSTER_BOUNDED",
    "ASSUME_VALUE_FIXED_AT_UNBOND",
    "ASSUME_SLASH_BURNS_WHOLE_BONDS",
    "ASSUME_REORG_DEPTH_BOUNDED",
    "ASSUME_VALUES_WITHIN_MAX_MONEY",
    "ASSUME_RATE_INDEPENDENT_OF_BOND_AGE_AND_SIZE",
];

#[cfg(test)]
mod tests {
    /// The register's `## ASSUME_…` headings are exactly [`super::NAMES`]. Skipped where the
    /// register is not present (it lives outside the repository).
    #[test]
    fn register_matches() {
        let Some(home) = std::env::var_os("HOME") else { return };
        let path = std::path::Path::new(&home).join("share/bond-accel/assumptions.md");
        let Ok(text) = std::fs::read_to_string(&path) else {
            eprintln!("skipped: no register at {}", path.display());
            return;
        };
        let mut in_register: Vec<&str> = text.lines().filter_map(|l| l.strip_prefix("## ")).filter(|h| h.starts_with("ASSUME_")).map(str::trim).collect();
        let mut in_code: Vec<&str> = super::NAMES.to_vec();
        in_register.sort();
        in_code.sort();
        assert_eq!(in_register, in_code, "the register at {} and assumptions.rs name different assumptions", path.display());
    }
}
