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

- `prune_k(C)` is `C` with its last `k` blocks removed, with genesis as the floor.
- `A ⪯ B` means `A` is an ancestor of `B` or equal to it, and `A ≺ B` means `A ⪯ B` and `A ≠ B`. `⪯bc` and `⪯bft` say which chain's parent links are meant.
- `A` and `B` conflict when neither is an ancestor of the other. `lca(A, B)` is their last common ancestor.
- `bc` and `bft` name the two sides generically: `Π_bc` is the best-chain protocol (here proof of work) and `Π_bft` the BFT protocol (here Tendermint, section 6).
- Times are totally ordered, and an execution fixes which events happen and when. A node is honest at time `t` if it has followed the protocol up to and including `t`. `best_i^t` is node `i`'s best chain at time `t`, and `fin_i^t` its local finality (section 9).

# CONTENTS

- [**Part I** — What Crosslink is and why](introduction/crosslink-in-brief.md)
  - [1. Purpose](introduction/crosslink-in-brief.md)
  - [2. The one-paragraph version](introduction/crosslink-in-brief.md)
- [**Part II** — The two chains](design/trailing-finality/two-chains.md)
  - [3. The proof-of-work side: the fat pointer and where it lives](design/trailing-finality/two-chains.md)
  - [4. The BFT side: certificates and `σ`](design/trailing-finality/chain-rules.md)
  - [5. Mutual reference and its consequences](design/trailing-finality/two-chains.md)
  - [6. The BFT implementation](design/bounded-tendermint.md)
  - [7. Networking and sync](design/network-protocol.md)
  - [8. Bootstrap and activation](design/trailing-finality/activation.md)
- [**Part III** — What finality means here](design/trailing-finality/fork-choice.md)
  - [9. The sticky choice rule](design/trailing-finality/fork-choice.md)
  - [10. Kinds of finality and which ledger state is current](design/trailing-finality/finality-and-ledger-state.md)
- [**Part IV** — Stake](design/staking/finalizers-and-rosters.md)
  - [11. Finalizers and rosters](design/staking/finalizers-and-rosters.md)
  - [12. Delegation bonds](design/staking/bonds.md)
    - [Bond Actions and States](design/staking/bonds.md)
  - [13. Staking days](design/staking/bonds.md)
  - [14. Rewards](design/staking/rewards.md)
    - [Rewards Distribution](design/staking/rewards.md)
  - [15. Accounting and the acceleration structure](design/staking/rewards.md)
- [**Part V** — Punishment](design/slash-forks.md)
  - [16. Social slashing](design/slash-forks.md)
- [**Part VI** — Open questions](zips.md)
