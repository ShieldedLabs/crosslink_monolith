# Zcash Crosslink Design Overview

**Project:** Crosslink (Zcash)

**Status:** Living document — draft 10. Draft 7 plus material folded in from four working notes: `slashing_constraints`, `network_design`, `bootstrap_and_stake_rewards`, `storing_crosslink_in_pow`. Items marked [TBC] are unsettled or were cut off in dictation.

**Related:** *Nikete's Mechanism Design Audit of Crosslink Zebra* (recommended reading for Part IV).

**How to read this document:** The main body text is specification. Supporting material is folded into collapsible sections tagged by category: **Rationale** (what motivates a design choice), **Implementation detail** (details of the current or possible implementations), and **Other details**.

## Terminology used in the working notes and adopted here

- `TFC` — the BFT certificate ("trailing finality certificate").
- `lockbox` — the finalizer bank account of section 14.
- `NSM` — Zcash's network sustainability mechanism (burn/reissue).
- `Tenderlink` — the BFT (Tendermint-derived) node component and its networking; `PoWLink` — the PoW block side-channel.

## Notation

- `prune_k(C)` is `C` with its last `k` blocks removed, with genesis as the floor; the *TFL Book* writes `C ⌈bc^k`.
- `A ⪯ B` means `A` is an ancestor of `B` or equal to it, and `A ≺ B` means `A ⪯ B` and `A ≠ B`. `⪯bc` and `⪯bft` say which chain's parent links are meant.
- `A` and `B` conflict when neither is an ancestor of the other. `lca(A, B)` is their last common ancestor.
- `bc` and `bft` name the two sides generically, as the *TFL Book* does: `Π_bc` is the best-chain protocol (here proof of work) and `Π_bft` the BFT protocol (here Tendermint, section 6).

## Relation to Crosslink 2

This design is the Crosslink 2 construction of the *TFL Book* at pinned revision [`daira/tfl-book@fe6e1d6`](https://github.com/daira/tfl-book/tree/fe6e1d6f403f62da46c64e8f5a7db3cb188ffae2), with these changes:

- No Stalled Mode, and so no Finality Depth rule and no bounded-available chain `ba_μ` (section 10).
- Sticky fork choice: a node never switches to a chain that excludes its own `fin` (section 9).
- `fin` is persisted, so it survives a restart (section 9).
- Strict Linearity: a TFC never repeats its parent's snapshot, and an honest proposer waits for a new PoW block instead (section 4).

# CONTENTS

- [**Part I** — What Crosslink is and why](crosslink-design-overview-20260914/01-purpose.md)
  - [1. Purpose](crosslink-design-overview-20260914/01-purpose.md)
  - [2. The one-paragraph version](crosslink-design-overview-20260914/02-one-paragraph-version.md)
- [**Part II** — The two chains](crosslink-design-overview-20260914/03-proof-of-work-side.md)
  - [3. The proof-of-work side: the fat pointer and where it lives](crosslink-design-overview-20260914/03-proof-of-work-side.md)
  - [4. The BFT side: certificates and `σ`](crosslink-design-overview-20260914/04-bft-side.md)
  - [5. Mutual reference and its consequences](crosslink-design-overview-20260914/05-mutual-reference.md)
  - [6. The BFT implementation](crosslink-design-overview-20260914/06-bft-implementation.md)
  - [7. Networking and sync](crosslink-design-overview-20260914/07-networking-and-sync.md)
  - [8. Bootstrap and activation](crosslink-design-overview-20260914/08-bootstrap-and-activation.md)
- [**Part III** — What finality means here](crosslink-design-overview-20260914/09-sticky-fork-choice.md)
  - [9. The sticky choice rule](crosslink-design-overview-20260914/09-sticky-fork-choice.md)
  - [10. Kinds of finality and which ledger state is current](crosslink-design-overview-20260914/10-kinds-of-finality.md)
- [**Part IV** — Stake](crosslink-design-overview-20260914/11-finalizers-and-rosters.md)
  - [11. Finalizers and rosters](crosslink-design-overview-20260914/11-finalizers-and-rosters.md)
  - [12. Delegation bonds](crosslink-design-overview-20260914/12-delegation-bonds.md)
    - [Bond Actions and States](spec/bond-actions-and-states.md)
  - [13. Staking days](crosslink-design-overview-20260914/13-staking-days.md)
  - [14. Rewards](crosslink-design-overview-20260914/14-rewards.md)
    - [Rewards Distribution](spec/rewards-distribution.md)
  - [15. Accounting and the acceleration structure](crosslink-design-overview-20260914/15-accounting.md)
- [**Part V** — Punishment](crosslink-design-overview-20260914/16-social-slashing.md)
  - [16. Social slashing](crosslink-design-overview-20260914/16-social-slashing.md)
- [**Part VI** — Open questions](crosslink-design-overview-20260914/open-questions.md)
