//! Payout policies: the rules a model must implement, independent of how it stores state.
//!
//! The PoS total per block is an input (see `ASSUME_POS_TOTAL_INDEPENDENT_OF_BONDS`); a policy
//! says how it is divided. [`Dust`] is not part of the policy: it is how a model disposes of
//! what integer division leaves over, and models differ in which they can do.

/// One part in this goes to finalizers, as `FINALIZER_COMMISSION_DIVISOR` in zebra-state
/// (`tests/real_code.rs` checks they agree).
pub const COMMISSION_DIVISOR: u64 = 10;

/// How the finalizers' part is taken and divided.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Commission {
    /// From FeaturenetUpgrade1: `floor(R / 10)` is the finalizer pool, divided over the roster by
    /// stake (bonds plus bank); the rest is the bond pool.
    RosterByStake,
    /// The design overview: the finalizer pool divided equally over the roster.
    RosterEqual,
    /// Before FeaturenetUpgrade1: each earner's share is of the whole `R`, and a tenth of a
    /// bond's share goes to its finalizer's bank when that finalizer is on the roster. The rate
    /// a bond earns then depends on its finalizer's roster membership.
    PerBondToRosterTarget,
}

/// Which banks earn from the bond pool. In every case a non-empty bank counts toward its
/// finalizer's stake for ranking: the node already treats a bank as a virtual bond
/// (`zebra-state/src/service.rs`), and these differ only in which banks earn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BankEarns {
    /// Current rule: only the non-empty banks of roster finalizers, which keeps per-block bank
    /// work bounded by the roster when banks are paid eagerly.
    RosterOnly,
    /// Off-roster banks earn too (`ASSUME_BANK_IS_VIRTUAL_BOND`), which costs nothing per block
    /// once banks are shares in the pool.
    Always,
    /// No bank earns; banks only collect commission.
    Never,
}

/// What a model does with the zats integer division leaves over.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dust {
    /// Current rule: to the biggest earner (bonds before banks, then the smallest key); the
    /// finalizer pool's to the top of the roster.
    ToBiggest,
    /// Burned.
    Burn,
    /// One zat each to the largest fractional remainders (Hamilton), ties to the smallest key.
    LargestRemainder,
    /// Left in the pool it came from, so it accrues to that pool's holders (share pools only).
    ToPool,
}

/// What a roster finalizer missing a block's signature changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Participation {
    /// Nothing: today's rule.
    Ignored,
    /// The finalizer pool is shared only among roster finalizers that signed.
    CommissionToSigners,
    /// As `CommissionToSigners`, and bonds aimed at a roster finalizer that did not sign earn
    /// nothing that block (their share is burned). Their rate then depends on their finalizer.
    ForfeitNonSigners,
}

/// Which finalizers missed a block: a deterministic hash of (seed, height, finalizer) below a
/// threshold, so every model and reference sees the same absences.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Absence {
    pub seed: u64,
    pub height: u32,
    /// Probability of absence, per million.
    pub per_million: u32,
}

impl Absence {
    pub fn absent(&self, f: u32) -> bool {
        if self.per_million == 0 {
            return false;
        }
        // SplitMix64 over the three inputs.
        let mut x = self.seed ^ ((self.height as u64) << 32) ^ f as u64;
        x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^= x >> 31;
        (x % 1_000_000) < self.per_million as u64
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Policy {
    /// The active roster's size, `active_roster_max_n`.
    pub roster_n: usize,
    pub commission: Commission,
    pub bank_earns: BankEarns,
    /// The bond pool pays at most `earning * num / den` in a block; the rest is burned. A cap on
    /// the per-block rate, so a tiny stake alone cannot earn an unbounded rate.
    pub rate_cap: Option<(u64, u64)>,
    /// Below this much earning stake the bond pool is burned instead of paid.
    pub min_stake: Option<u64>,
    /// Whether a bank counts toward its finalizer's stake when the finalizer was not on the
    /// previous block's roster (an idle bank). True today; false is a candidate rule change that
    /// keeps the ranking pure shares. The bank still exists and can be converted into a bond.
    pub idle_bank_counts: bool,
    /// Compound once per this many blocks instead of every block. Within a period a bond's
    /// rewards accrue to a pending balance that earns nothing; at the period's end they join its
    /// principal. Every bond earns for exactly the blocks it was present (time-weighted).
    pub compound_period: Option<u32>,
    pub participation: Participation,
}

impl Policy {
    /// The rule from FeaturenetUpgrade1 on.
    pub const FU1: Policy =
        Policy { roster_n: 100, commission: Commission::RosterByStake, bank_earns: BankEarns::RosterOnly, rate_cap: None, min_stake: None, idle_bank_counts: true, compound_period: None, participation: Participation::Ignored };
    /// The rule before FeaturenetUpgrade1.
    pub const LEGACY: Policy =
        Policy { roster_n: 100, commission: Commission::PerBondToRosterTarget, bank_earns: BankEarns::RosterOnly, rate_cap: None, min_stake: None, idle_bank_counts: true, compound_period: None, participation: Participation::Ignored };

    /// How much of `pool` the earners are paid when `earning` zats earn; the rest is burned.
    pub fn payable(&self, pool: u64, earning: u128) -> u64 {
        if self.min_stake.is_some_and(|m| earning < m as u128) {
            return 0;
        }
        match self.rate_cap {
            // At most `pool`, so it fits u64.
            Some((num, den)) => (pool as u128).min(earning * num as u128 / den as u128) as u64,
            None => pool,
        }
    }

    pub fn label(&self) -> String {
        let c = match self.commission {
            Commission::RosterByStake => "roster-by-stake",
            Commission::RosterEqual => "roster-equal",
            Commission::PerBondToRosterTarget => "per-bond",
        };
        let b = match self.bank_earns {
            BankEarns::RosterOnly => "banks-roster",
            BankEarns::Always => "banks-always",
            BankEarns::Never => "banks-never",
        };
        let mut label = format!("{c}/{b}/N{}", self.roster_n);
        if let Some((num, den)) = self.rate_cap {
            label += &format!("/cap{num}:{den}");
        }
        if let Some(m) = self.min_stake {
            label += &format!("/min{m}");
        }
        if !self.idle_bank_counts {
            label += "/idle-banks-uncounted";
        }
        if let Some(p) = self.compound_period {
            label += &format!("/compound-every-{p}");
        }
        match self.participation {
            Participation::Ignored => {}
            Participation::CommissionToSigners => label += "/commission-to-signers",
            Participation::ForfeitNonSigners => label += "/forfeit-non-signers",
        }
        label
    }
}
