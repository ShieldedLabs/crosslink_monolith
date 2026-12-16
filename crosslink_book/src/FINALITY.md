# Finality in Zebra Crosslink

This document describes how Zebra Crosslink implements finality: the quantities it stores beside
the protocol's, where each is computed and written, what each consumer may read, and where the
code at this revision falls short. The protocol it implements is the Specification's: the BFT
side and its validity rules in [section 4](crosslink-design-overview-20260914/04-bft-side.md),
mutual reference in [section 5](crosslink-design-overview-20260914/05-mutual-reference.md),
sticky fork choice and the update of `fin` in
[section 9](crosslink-design-overview-20260914/09-sticky-fork-choice.md), and the kinds of
finality in [section 10](crosslink-design-overview-20260914/10-kinds-of-finality.md). This
document does not restate it.

It keeps two layers apart:

- **Zebra Crosslink**: the behavior this tree implements. Statements in this layer are
  requirements, including where the code does not meet them yet.
- **Current tree**: the code at this revision of the repository. Statements in this layer
  describe code that the implementation changes, and are not requirements.

| section | layer |
|---|---|
| §1 Scope | the current tree's parameters |
| §2 Terminology | Zebra Crosslink; the Zebra-specific quantities note their current-tree form |
| §3 Protocol model | the definitions and rules this document builds on, with what is specific to Zebra |
| §4 Fork choice | where the Specification defines it; §4.3 ends with the implementation and the current tree |
| §5 Implementation inventory | current tree |
| §6 Divergences | current tree, measured against Zebra Crosslink |
| §7 Names and consumer contracts | Zebra Crosslink |
| §8 Implementation status and pitfalls | current-tree facts that constrain the implementation |

Where a section mixes layers, a paragraph opens with its layer in bold.
[A Visual Guide to Finality and Fork Choice](guides/finality-and-fork-choice.md) draws the
cases.

## 1. Scope and source maturity

The Specification defines the notation used here
([Notation](crosslink-design-overview-20260914.md#notation)). This document writes `bc_best` for
the node's best chain, PoW block for a block of Zcash's proof-of-work chain, and TFC for a block
of the BFT chain. Each TFC carries `σ` PoW headers and finalizes the parent of the first of
them; each PoW block names a TFC in `context_bft`. §3 states, in order, the definitions this
document builds on.

The properties Crosslink must have, safety and liveness under assumptions on proof of work and
on the BFT protocol, and the argument for them, are the
[Finality ZIP's Security argument](zips/draft-shieldedlabs-crosslink-finality.md#security-argument).
This document states no security claim of its own.

**Current tree.** The prototype sets `σ = 4` in `librustzcash/zcash_primitives/src/bft.rs`
(`PROTOTYPE_PARAMETERS`). The source code explicitly warns that this value has not been
verified as secure or performant. The design has no parameter bounding the finality gap: no such
parameter is in `ZcashCrosslinkParameters` or the node configuration, and the test format's
parameter instruction writes a zero in the slot a gap bound would take (§3.3).

## 2. Terminology and layers

The protocol quantities `bc_best`, `candidate(H)`, `fin` and `bft_final_snapshot`, and the
invariants between them, are defined in the Specification's
[section 10](crosslink-design-overview-20260914/10-kinds-of-finality.md). No protocol quantity
lies between `bc_best` and `fin`.

Those quantities do not exhaust the meanings carried by "final" in this tree. Zebra also
has:

- a **canonical-finalized policy point**, `canonical_finalized_tip`, that makes only chains
  containing that point eligible for local activation;
- a **physical database-commit boundary**, the finalized database's tip, which advances only
  after the finalized-state write has succeeded; and
- a **legacy reorg-depth marker**, roughly `tip − MAX_BLOCK_REORG_HEIGHT`. It has no consumer
  in the current tree, whose finality RPCs no longer substitute it when no Crosslink marker
  exists. It is listed here so that it is not reintroduced under a Crosslink name.

Protocol `fin` and these Zebra quantities must not share an undocumented storage slot. Under
highest-work fork choice with no finalized floor, `fin` can remain fixed on a branch that `bc_best` no longer
contains. A finalized-prefix policy instead enforces `canonical_finalized_tip ⪯ canonical_tip`
locally, which is an additional chain-activation and state policy (§4.2).

**Current tree.** The floor is `fin`, advanced where the best chain changes and committed as it
advances, so the two quantities coincide (§5.2).

**Zebra Crosslink.** Under sticky fork choice (§4.3) the policy floor is `fin` itself, so
`canonical_finalized_tip` and `fin` are one quantity. Two stored values remain: `fin`, persisted in the finalized database
as its own block hash, and the database's finalized tip, which is the higher of `fin` and the
block Zebra commits at reorg depth. The finalized tip equals `fin` while finality lags the
best tip by less than about `MAX_BLOCK_REORG_HEIGHT` blocks. Past that lag the depth commit
runs ahead of `fin`. If it comes to lie on a branch that excludes `bft_final_snapshot`, the node
can no longer follow `Π_bft` and drops BFT (§4.3).

## 3. Protocol model

### 3.1 `snapshot`, `LF`, and `candidate`

Each non-genesis TFC `B` carries `B.headers_bc`: exactly `σ` PoW headers, deepest first. The block
it finalizes, `snapshot(B)`, is the parent of the first header, so the snapshot is `σ`-confirmed
by construction. The genesis TFC's snapshot is the PoW genesis block. A PoW block `H` names a TFC
in `H.context_bft`, and `LF(H)` is that TFC. Pointers resolve only against decided TFCs, so
`LF(H)` is always final. For a chain `C`, `prune_σ(C)` is `C` with its last `σ` blocks removed.
The candidate finalization point of a block is

```text
candidate(H) := lca(snapshot(LF(H)), prune_σ(H))
```

where `lca` is the lowest common ancestor: the block the TFC finalizes, or the block `σ`
confirmations below `H`, whichever is lower on `H`'s chain. The Specification defines these
in [section 4](crosslink-design-overview-20260914/04-bft-side.md),
[section 5](crosslink-design-overview-20260914/05-mutual-reference.md#pow-depends-on-bft), and
[section 9](crosslink-design-overview-20260914/09-sticky-fork-choice.md#how-fin-moves).

**Zebra Crosslink** keeps the store of decided TFCs that `LF` resolves against in
`zebra-state`, beside the chain it is resolved against (§7.1); in the current tree it is
`BftChain::blocks` (§5.5).

### 3.2 `fin`: node-local monotone memory

`fin` is never set from a BFT decision directly. On every change of `bc_best`, the node computes
`N := candidate(bc_best)`. If `fin ⪯ N`, then `fin := N`. Otherwise `fin` stays, and if `N`
conflicts with `fin` (neither is an ancestor of the other), the node records a finalization safety
hazard: the best chain and the history of `fin` back to the last update that was an ancestor of
`N`. A candidate that merely falls behind `fin` during a reorganization leaves `fin` unchanged and
is no hazard, which is why `fin` is node-local state rather than a function of the tip. So `fin`
only advances along the node's own best chain and never backwards, and it is persisted, so it
survives a restart. The candidate is clamped to `prune_σ` because a lowest common ancestor is an
ancestor of both its arguments; every value of `fin` therefore lay at or below `prune_σ` of the
node's best chain at some earlier time (the Local fin-depth lemma), a block the node had itself
buried `σ` deep. The Specification states the rule in
[section 9](crosslink-design-overview-20260914/09-sticky-fork-choice.md#how-fin-moves).

### 3.3 No bounded availability

Crosslink has no bound on how far the best chain can run ahead of `fin`: no finalization gap
bound, no Finality Depth rule that admits a PoW block past such a bound only if it is a restricted
(for example coinbase-only) block, no Stalled Mode, and no client view that is both available and
guaranteed to extend `fin`. The consequences:

- `candidate(best)` can lag at no cost in validity. Extension permits `LF(H) = LF(parent(H))`, so
  reusing the parent's `context_bft` always satisfies Valid Context and Last Final Snapshot. While
  the BFT protocol is live, `fin` advances only because miners follow the context-selection
  procedure (§3.4), which is not a validity rule.
- The finality gap is unbounded, and nothing restricts which transactions a block far past the
  snapshot may carry.
- An application that does not want to stop with finality reads the best tip or a confirmation
  prefix (§3.5).

Sticky fork choice keeps `fin ⪯ best`, as a chain-selection policy; it does not limit the gap
and costs local liveness whenever the dominant chain excludes `fin` (§4.3). The Specification
gives the full account in
[section 10](crosslink-design-overview-20260914/10-kinds-of-finality.md#no-bounded-availability).

### 3.4 Validity rules and honest production

A TFC `B` is valid only if, beside the BFT protocol's own rules:

- **Tail Confirmation:** `B.headers_bc` is `σ` consecutive PoW headers, each naming the one below
  as parent and each with valid proof of work, and the deepest names as parent a block the
  validator holds.
- **Strict Linearity:** `snapshot(parent(B)) ≺ snapshot(B)` on one PoW chain, unless `parent(B)`
  is the genesis TFC. Final snapshots move strictly forward along one chain.

A PoW block `H` is valid only if, beside Zcash's rules:

- **Valid Context:** the TFC `H.context_bft` names is valid.
- **Extension:** `LF(parent(H)) ⪯ LF(H)` on the BFT chain.
- **Last Final Snapshot:** `snapshot(LF(H)) ⪯ H`: the snapshot of the TFC a block cites lies on the
  block's own chain. A block whose snapshot is not yet known is deferred, not rejected.

Together with the BFT protocol's agreement on decided TFCs, Linearity puts the snapshots of final
TFCs on one PoW chain, and Last Final Snapshot with the `σ` carried headers makes each candidate a
`σ`-confirmed prefix of the observer's best chain. The properties this gives are stated, and
argued, in the Finality ZIP's
[Security argument](zips/draft-shieldedlabs-crosslink-finality.md#security-argument).

Honest behaviour, which no validator can check:

- *Proposal.* An honest proposer carries the `σ`-block tail of its own best chain, if that tail
  satisfies Strict Linearity against the parent TFC. Otherwise it makes no proposal until a new PoW
  block makes one possible, and it makes none until its best chain is at least `σ + 1` blocks long.
  A decision at PoW tip `T` therefore finalizes `T − σ`. This design's proposer also clamps the
  snapshot to at most 40 blocks above the previous final snapshot; no validator checks the clamp.
- *Context selection.* An honest miner sets `context_bft` to the tip of a longest chain among
  eligible valid TFCs, ties broken by final-snapshot score and then by hash. Reusing the parent's
  `context_bft` is always valid.
- *Reorganizations.* Let `B` be the newest final TFC. When the best chain reorganizes onto a branch
  forking below `snapshot(B)`, the branch's tail fails Linearity, so proposers on it make no
  proposal, and no block on it can cite `B` or a later TFC, so `candidate` stays at or below the
  fork. Finality for nodes on that branch resumes when a chain containing `snapshot(B)` is best
  again.
- *Finality lag.* The first PoW block that can cite a decision at tip `T` is `T + 1`, and only if
  its template was built after the decision arrived. Local finality therefore trails the best tip by
  at least `σ + 1` blocks in steady state; each block built from an older template adds one more.

The Specification gives these in
[section 4](crosslink-design-overview-20260914/04-bft-side.md).

**Current tree.** It enforces Valid Context, Extension, Last Final Snapshot, Tail Confirmation,
and non-strict Linearity, `snapshot(parent(B)) ⪯ snapshot(B)`, rather than Strict Linearity
(§6.2).

### 3.5 Prefix Consistency and client exposure

Prefix Consistency is a property assumed of the PoW protocol, not a Crosslink rule: for honest
observations at `t ≤ u`, `prune_σ(best_i^t) ⪯ best_j^u`. `fin` does not enforce it. The best tip
and a confirmation prefix `prune_k(best)` are PoW views whose security is PoW's own. A confirmation
prefix can lie below `fin` even when every assumption holds, and can conflict with `fin` only if
Prefix Consistency at `σ` has failed.

A node withholds `fin` from clients until it has synced: until a baked-in BFT checkpoint precedes
`LF(best)`, the checkpoint's snapshot precedes `fin`, and `fin` is recent. This is a sync-safety
condition on exposure, not a consensus rule. The Specification gives these in
[section 10](crosslink-design-overview-20260914/10-kinds-of-finality.md#client-views).

**Zebra Crosslink** marks with an `@Todo` where the sync-safety condition applies and does not
implement it; the current tree has neither.

## 4. Highest-work fork choice and finalized-prefix policy

### 4.1 What highest-work fork choice selects

Highest-work fork choice picks the valid chain with the most work. Validity binds each block only
to the TFC it cites, and a chain can keep citing an older TFC, so the rule does not require the
best chain to contain `fin`: a node can follow a heavier chain that excludes its finalized block
and leave `fin` on an abandoned branch. A stricter rule would require the best chain to extend the
snapshot of the newest final TFC in view; that point need not lie on any chain the node has
selected, nor be `σ`-confirmed in one, and Crosslink does not adopt the rule. Sticky fork choice
floors at `fin`, which lies on the node's own best chain at or below `prune_σ`, and so refuses a
subset of what that stricter rule refuses. The Specification gives the comparison in
[section 9](crosslink-design-overview-20260914/09-sticky-fork-choice.md).

### 4.2 The additional Zebra policy

A finalized-prefix eligibility rule takes the highest-score chain among the valid chains that
contain `local_finalized_tip`. Sticky fork choice is that rule with `local_finalized_tip := fin`
([section 9](crosslink-design-overview-20260914/09-sticky-fork-choice.md)).

**Current tree.** The floor is `fin`, and the rule is sticky fork choice (§4.3): committing
`fin` discards the non-finalized branches that do not hold it, which makes the policy physical. The protocol does not mandate that.

### 4.3 Sticky fork choice

The rule, its properties, and its behavior by situation are in the Specification's
[section 9](crosslink-design-overview-20260914/09-sticky-fork-choice.md).

Equal-work chains are ordered by tip hash, which is Zebra's existing tiebreak: `Chain::cmp` in
`zebra-state/src/service/non_finalized_state/chain.rs` orders equal-work chains by tip hash
bytes, and `NonFinalizedState::best_chain` takes the greatest. That doc comment records that the
Zcash protocol specification instead prefers the block received first.

#### Implementation in Zebra Crosslink

These are requirements; §5 describes the current tree. The rule is implemented through the
finalized database rather than as a separate chain filter:

- On every change of `bc_best`, the node computes `N := candidate(bc_best)`. If `fin ⪯ N` and
  `N ≠ fin`, it finalizes up to `N` and stores `N` as `fin`. A candidate at or below `fin`
  changes nothing. The candidate computation and both writes belong to the code that changed the
  best chain, so they are one synchronous sequence rather than a request that can fail partway
  (§7.1).
- The commit discards every non-finalized chain that does not contain `N`, and Zebra rejects
  blocks that fork below its finalized tip. Chains that exclude `fin` therefore never enter the
  node's view, which is the switch condition of the Specification's section 9. That rejection is the refused switch; the
  node reports it on stdout, and a persisted hazard record is an `@Todo`.
- `fin` is stored in the finalized database as its own block hash, so the floor survives a
  restart. The database's finalized tip is the higher of `fin` and the reorg-depth commit (next
  bullet), so finality readers take `fin`, never the finalized tip.
- A BFT decision does not change the finalized state. It advances `bft_final_snapshot` (§2),
  which can lie on a chain that is not `bc_best`. Only a later `bc_best` change moves `fin`, and
  only by the rule above.
- The node syncs the chain leading to `bft_final_snapshot` whether or not it is `bc_best`, as
  long as that chain forks above the depth-committed block. It is then
  a chain of the non-finalized state, exempt from the pruning that drops the lowest-work chains
  past `MAX_NON_FINALIZED_CHAIN_FORKS`, and it survives a restart through the non-finalized
  backup. Every chain carries its aggregated stakes per block, beside the per-block
  `bond_rewards` and `finalizer_commissions` it already unwinds, so the validator set at any held
  block is a lookup, on either side of a finalized tip (§7.3). Under Linearity that chain contains
  `fin`, so it remains eligible, and the node switches to it once it has more work. PoW block
  validity, TFC validity and roster computation are therefore one synchronous domain in
  `zebra-state` (§7.1).
- Zebra also commits the root of the best chain to the finalized database once the chain is
  longer than `MAX_BLOCK_REORG_HEIGHT` (from `zcash_protocol::consensus`, applied in
  `zebra-state/src/service/write.rs`). The value in the current tree is 99. Upstream Zebra
  raised it to 999, and that change was lost when this tree was rebased onto new Zebra, so 999
  is the intended value; the depths of 99 written elsewhere in this document follow the tree.
  Chains forking below that point are no longer in view of that database.
  On a Zebra node the effective floor is the higher of `fin` and that depth-committed block.

  The depth commit is never held back. A node whose BFT has stalled, for any length of time or
  forever, keeps committing its PoW best chain and remains a working PoW node with a frozen
  `fin`.

  `MAX_BLOCK_REORG_HEIGHT` is therefore also the limit on what `Π_bft` can make a node follow.
  One finalized database cannot be rewound to take another branch, so a decision whose chain
  forks below the node's committed tip cannot be followed. The node then drops BFT: it stops
  proposing, validating and fetching blocks for `Π_bft`, ends its BFT task and closes that
  task's socket, keeps running on its own chain as proof of work with `fin` frozen, and reports
  the condition as an error, repeatedly. Peers are sent nothing; they see the node go quiet. Its operator
  deletes the database and resyncs to rejoin. There are two cases:

  - `bc_best` forks below `bft_final_snapshot` and runs the reorg depth past the fork, so the
    depth commit writes a block that conflicts with `bft_final_snapshot`. If every node follows
    that branch, `Π_bft` stops for the whole network (the Specification's section 4).
  - A block on a decided chain conflicts with a block the node has already committed, as after
    a partition longer than the reorg depth. A block counts as on a decided chain only when it
    is the snapshot of a proposal holding a decision's worth of precommits from the node's own
    roster, or an ancestor of one, so a single proposer cannot make a node drop BFT.

  A stall alone never does this. When `Π_bft` resumes on the chain the node committed, the
  snapshot is a committed block, however deep, and its roster is read from the database.

  Whether a node should stop, rather than ignore a chain that forks below its committed tip, is
  a policy choice, and it is the same choice whether that chain is only heavier or also decided.
  Zebra Crosslink ignores it in both cases.

#### Current tree

- It computes `fin` where the best chain changes and commits up to it, which discards the
  non-finalized branches that do not hold it (§4.2, §6.3). A decision alone moves nothing.
- It enforces Linearity and Last Final Snapshot (§6.2).
- Both orders of observation are tested on a single node. The test
  `crosslink_pow_follows_the_heaviest_chain_until_fin_moves_to_the_decided_branch` keeps the node
  on the heavier branch while `fin` is below the fork point, switches it to the decided branch
  once that branch has more work, and then has it refuse the other branch. The test
  `crosslink_reject_pow_chain_fork_that_is_competing_against_a_shorter_finalized_pow_chain`
  delivers a heavier branch after `fin` has passed the fork point, and the node refuses it. No
  test runs a node more than `MAX_BLOCK_REORG_HEIGHT` blocks past the fork point on the heavier
  branch, so dropping BFT in that case is untested.

## 5. Current tree: implementation inventory

Everything in this section describes the current tree, not requirements. It refers to symbols
in the tree this document ships with; symbol names are preferred over brittle working tree
line numbers.

### 5.1 The two finality markers and their write paths

`zebra-crosslink/zebra-state/src/new_network/fin.rs` holds `fin`, the block this node has
finalized. It is a cache of the single row of the `crosslink_fin` column family, loaded by
`fin::load` at startup and advanced only by `fin::advance`, which runs on the sync thread that
owns the block writer, so the marker has exactly one writer. `fin::candidate` computes
`candidate(bc_best)`, and `WriteBlockWorkerTask::crosslink_update_fin` applies the §3.2 rule
where a commit changes the best chain.

`zebra-crosslink/zebra-state/src/new_network/bft.rs` holds the other marker,
`BftChain::bft_final_snapshot`: the snapshot of the last decided TFC, which is what
`Π_bft` has finalized rather than what this node has (§3.2). `BftRunner::store_decision` assigns it, and
`BftRunner::restore` replays it from the stored chain. Its readers are the BFT proposal path,
the `+40` clamp, the reorg-depth commit's conflict check, and the non-finalized pruning exemption — all
inside `zebra-state`, because a block it names is not final for this node until `fin` reaches
it (§2).

Both markers take `snapshot(new_block) = parent(new_block.headers[0])` from
`BftBlock::snapshot_block_hash`, the one accessor through which every reader derives the
finalized block (§8.1).

When `fin` is absent, the finality RPCs return `None`. They previously substituted a Zebra
reorg-depth location derived from the state block locator, so that the API changed semantics
depending on whether Crosslink had produced a value; that substitution and its helper have been
removed. Removing it was safe because the substitution reached only the RPC-facing readers of
the marker: the finalized-tip, block-status and transaction-status answers. Every consensus-,
state-, and GUI-side reader takes `fin` directly and never saw the substituted value.

The Crosslink service no longer carries a second copy of the marker: `current_bc_final`, which
was written during startup restore and read nowhere, has been deleted.

### 5.2 Irreversible commitment and ordering

`BftRunner::store_decision` assigns `bft_final_snapshot` and stores the decision. It commits nothing:
the finalized state follows `fin`, which `WriteBlockWorkerTask::handle_commit` advances where
the best chain changes. Tenderlink therefore no longer waits on a finalized-state write to
start the next round, and no reader can observe a `fin` whose block is not committed, because
`fin::advance` runs after `handle_crosslink_finalize` returns and writes the row before it
publishes.

The state behavior depends on whether the hash is known:

- `new_network` accepts a hash found in any non-finalized chain or in the finalized database.
  `NonFinalizedState::crosslink_finalize` retains the chain containing a known side-chain hash,
  but `crosslink_update_fin` passes it only a hash already on the best chain, so finalizing no
  longer makes a branch canonical.
- a hash the state does not know never reaches the finalize call: `candidate` answers `None`
  while the snapshot is a block this node does not hold, and the TFC naming it is refused
  by `validate` for the same reason.
- the restore path makes a `KnownBlock` lookup for each stored decision's snapshot. A decision's
  row can outlive its snapshot, which may have been only in the non-finalized state when the
  node stopped. Restore replays the stored chain up to the first decision whose snapshot it
  cannot resolve, resumes BFT at that height, and fetches the snapshot as a decided-chain block.
  If that block conflicts with a committed one, BFT is dropped when it arrives (§4.3). A database
  that records an earlier drop starts with BFT dropped, whatever its stored chain holds.

The stored `fin` row is therefore both a `fin` implementation and a lower bound on the finalized
database's tip: it is written only after the commit it names has succeeded, so a crash leaves it
at or below that tip and never naming a block the database lacks.

### 5.3 Consumers

`fin` reaches:

- the `get_tfl_final_block_*`, block-finality and transaction-finality RPC methods, through the
  `CrosslinkFinalizedTip`, `CrosslinkBlockFinality` and `CrosslinkTxFinality` read requests;
- the GUI's finalized row and its visualization paging lower bound; and
- the notification subscribers of `fin::fin_change_rx`, reached through
  `CrosslinkFinalizedTipChange`.

`bft_final_snapshot` never reaches irreversible state commitment: the reorg-depth commit only
checks whether it is about to leave that block behind, and drops BFT if so (§4.3). Its other
readers are the BFT proposal path's `+40` clamp, the
pruning exemption, and the GUI's terminated-finalizer display, which passes it to
`terminated_finalizers_at` as the finalized bc-height so that the display and the consensus
roster share one derivation.

`BftChain::roster` is a write target, populated from the aggregated stakes at the decided
snapshot: the chain holding that block answers if it is still non-finalized, and the finalized
database answers otherwise (§8.1). That read is the node's own and is separate from any commit.

`fin::fin_change_rx` is a `tokio::sync::watch`, published beside the chain-tip channels and
handed out by the `CrosslinkFinalizedTipChange` read request; the RPC notification methods in
`zebra-crosslink/zebra-rpc/src/methods.rs` wait on it. Every `fin::advance` publishes on that
channel after the database row is written, so a notification names a block this node has already
committed. A watch rather than a broadcast: `fin` is monotone, so a subscriber that fell behind
wants the latest value and nothing else.

### 5.4 Current staking rewards

At the end of `Chain::push` in
`zebra-crosslink/zebra-state/src/service/non_finalized_state/chain.rs`:

- if no bond is active, empty `bond_rewards` and `finalizer_commissions` entries are pushed and
  no staking reward is minted; the empty entries keep positional reorg reversal aligned; and
- otherwise every block distributes its `pos_subsidy` (the staking share of the block subsidy:
  50 % of post-dev-fund issuance from the Crosslink activation height on, which
  `miner_fees_are_valid` withholds from the coinbase; the miner keeps the other 50 % plus all
  transaction fees). From FeaturenetUpgrade1, 90 % goes to active bonds pro rata by stake and
  10 % (`FINALIZER_COMMISSION_DIVISOR`) goes to the reward banks of the active roster's
  finalizers, weighted by their stake. Pools and the per-bond
  and per-finalizer amounts are recorded for exact reorg reversal. Issuance is conserved: when
  nothing is staked the share is burned, the miner never gets it.

`update_bonds_with_pos_issuance` in `zebra-crosslink/zebra-state/src/service.rs` allocates the
total pro rata with integer division, gives the remainder to the largest active bond (then
smallest key on a tie), and adds rewards to bond principal. Rewards therefore compound.

### 5.5 The Crosslink service crate

The decided bft-chain, the `tenderlink` engine and every reader of them live in `zebra-state`,
in `zebra-crosslink/zebra-state/src/new_network/bft.rs`. What is left of
`zebra-crosslink/zebra-crosslink` is about 1,000 lines in four files: `lib.rs`, holding the
service and the wallet, faucet and staking arms; `service.rs`, which constructs it; `viz2.rs`,
the GUI feed; and `test_format.rs`, the `.zeccltf` test driver. It exposes a tower `Service`
over `TFLServiceRequest` whose handlers take a tokio `Mutex` on `TFLServiceInternal`, which now
holds only the BFT message and error counters and the two BFT connection strings.
`tfl_service_main_loop` starts the visualizer and the test driver and then sleeps, because
`zebrad` treats the service task's exit as a node shutdown.

Nothing on a consensus path calls that service, and nothing calls into it from `zebra-state`.
Its callers outside the crate are `zebra-crosslink/zebra-rpc/src/methods.rs` — the staking,
wallet and faucet commands — and one site in `zebra-crosslink/zebrad/src/lightwalletd.rs`, which
asks for `Faucet`. No finality answer reaches it. The roster, the block template's fat pointer,
the recency status, activation, and every finality answer are `ReadStateService` requests
(`CrosslinkRoster`, `CrosslinkFatPointerToBftChainTip`, `CrosslinkRecencyStatus`,
`CrosslinkIsActivated`, `CrosslinkFinalizedTip`, `CrosslinkFinalizedTipChange`,
`CrosslinkBlockFinality`, `CrosslinkTxFinality`).

`BftChain` in `new_network::bft` is the decided bft-chain: `blocks` and `hash_to_height`,
`fat_pointer_to_tip`, `roster` — the validator set read at the snapshot of the previous decided
TFC — `bft_final_snapshot`, the marker of §5.1, and `is_activated`. It
sits behind one `RwLock`; the `new_network::sync` thread is its only writer, and every reader
outside that thread takes the read lock without an asynchronous call. Recency status is a
`tokio::sync::watch`, `RECENCY_STATUS` in `new_network::bft`.

`BftRunner`, owned by the `sync` loop, holds the `tenderlink` side. The five closures of
`tenderlink::entry_point` each send one `BftRequest` and await one reply; the loop drains that
channel where it used to sleep, so `propose`, `validate` and `store_decision` run on the thread that
holds the best chain, the non-finalized state, the finalized database and the commit path. A
decision commits nothing, so nothing on that path can reject one or hold up the round (§5.2).

`admit_fat_pointer` answers the Extension and Last Final Snapshot verdicts
(§6.2) as a pure function of the `BftChain` and a `ReadStateService`,
called under the read lock from the retain loop that filters blocks about to be committed.

The decided bft-chain is persisted in the finalized database, in three column families keyed by
BFT height: `bft_block_by_height`, `bft_fat_pointer_by_height` and `bft_proposal_sigs_by_height`.
`BftRunner::store_decision` writes all three in one batch once the decision's snapshot is held,
in the non-finalized state or the database, and before it applies the decision to the chain in
memory. A crash before the write leaves the chain one height short, and that height is decided
again on the next run. `BftRunner::restore` reads them back at startup to rebuild the chain and
`tenderlink`'s `ingest_startup_data`, recomputing each height's roster from the bonds at its
snapshot and the watermark `prev_finalized_bc_height` from the same lookup. A database past the
activation height holding no decided chain ends the process with a message rather than being
migrated or re-bootstrapped. A decision whose snapshot the database does not hold is where
replay stops: BFT resumes at that height and decides it again once PoW sync has the snapshot. A
recorded drop starts the node with BFT dropped (§5.2).

`force_feed_tfc` injects a decided TFC without `Π_bft`, as a message to the `sync`
thread. Its only caller is `test_format.rs`.

`fin::block_finality` answers block status inside one read request, against `fin` and the best
chain taken from the same state snapshot, so the answer cannot straddle a reorganization. A
block the node does not hold is not in its best chain, which is the answer it gives for one.

## 6. Current tree: divergences from Zebra Crosslink

Each item states a current-tree fact and, where it is not evident, the Zebra Crosslink behavior
it departs from.

### 6.1 Derivation and update trigger

- **Header order is enforced by validation, not by the type.** Honest proposal construction issues `FindBlockHeaders` with
  the snapshot block as the sole known hash. That request returns the headers *following* the
  intersection, ascending, so the proposal carries the `σ` blocks above the snapshot,
  deepest-first, and `parent(headers[0])` is the snapshot. `σ` headers suffice, because
  `headers[0]` carries the snapshot's hash in its parent field, and a validator must hold the
  snapshot block to validate the certificate anyway. `BftRunner::validate` enforces that order
  as part of Tail Confirmation, rejecting a block whose headers do not each name the one below
  as parent (§6.2). The type does not: `BftBlock::new` checks only the header count, and
  deserialization of network and stored blocks checks nothing. The snapshot is named by hash only; a consumer that needs
  its height asks the chain.
- **The candidate height is clamped, and the clamp is not `prune_σ`.** The proposal path
  computes `tip − σ` and then takes
  `min(tip − σ, bft_final_snapshot + 40)`. Only when that clamp does not bind is the stored
  marker `prune_σ(tip)`, i.e. `σ` confirmations. Whenever `tip − σ > marker + 40`, which is the normal regime during
  catch-up after a restart or a BFT stall, the candidate is `marker + 40` and the block is
  finalized far deeper than `σ`. Any statement of the form "the proposal path finalizes at
  `tip − σ`" is true only in the unclamped regime.
- **The improvement test runs before the clamp.** `is_improved_final` compares the proposal's
  snapshot height, `tip − σ`, against the stored marker, so every new PoW block is proposable
  at once. The clamp can only lower the snapshot to `marker + 40`, so it never turns an
  admitted proposal into a non-improving one.
- **Missing hazard record.** `crosslink_update_fin` holds `fin` where the candidate regresses,
  and refuses to move it onto a chain that does not hold it, but a refused switch is only
  reported on stdout: the safety incident of §3.2 is not distinguished from the benign
  regression in anything that survives a restart.

### 6.2 Validity rules

- The Last Final Snapshot rule is enforced on PoW block admission, beside the Extension rule in
  `new_network::bft::admit_fat_pointer`, with the same defer/reject split: a
  snapshot the state cannot yet place on a branch defers, and one it places off the block's own
  ancestry is rejected permanently. Ancestry is read with `ReadStateService::is_ancestor_of`,
  across every chain the state holds rather than the best chain alone.
- The Finality Depth rule and Stalled Mode are omitted by design (§3.3). The 512-block log
  threshold is diagnostic, not consensus.
- BFT validation enforces Linearity and Tail Confirmation in `BftRunner::validate`. Tail
  Confirmation is checked as the four things it is: exactly `σ` headers, each naming the one
  below it, the snapshot (the deepest header's parent) known to this state, and each header's
  own proof of work — a well-formed difficulty threshold within PoWLimit, a hash under it, and a
  valid Equihash solution (`header_pow_is_valid`). The blocks behind the headers are not
  required and never requested. Linearity compares the parent TFC's snapshot against this
  block's through an ancestry read. It enforces the non-strict form, `snapshot(parent) ⪯ snapshot`, not Zebra
  Crosslink's Strict Linearity (§3.4): a block whose snapshot equals its parent's skips the
  ancestry read and is accepted. A snapshot either check cannot resolve yet returns
  `Indeterminate` with the hash it needs; the sync loop requests such hashes from peers directly
  (`bft::missing_pow_blocks`), since they may lie outside every peer's near-tip window.
- The proposal path departs from honest proposal (§3.4) in two ways. When the `+40`
  candidate clamp in §6.1 binds, `headers_bc` is a window ending at `marker + 40 + σ`, not the
  tail of the proposer's `bc_best`; the window still satisfies Tail Confirmation. The clamp is a
  Zebra Crosslink design heuristic (§3.4). Where a proposer could repeat the parent's
  `headers_bc`, the path makes no proposal instead, as Zebra Crosslink requires (§3.4): when
  `is_improved_final` fails, and when the candidate's snapshot would fail Linearity against the
  parent TFC's. It also declines when the tail the chain returns is short or does not link
  to the candidate. The two reads behind the tail run on the writer thread, so no commit falls
  between them.
- PoW block production follows the honest context-selection procedure (§3.4) as far as validity
  requires: the block template's `CrosslinkFatPointerToBftChainTip` request cites the newest decided
  TFC whose `do_not_include_until_bc_height` admits the proposed height and whose snapshot
  lies on the chain the template extends. It does not implement the longest-chain-then-score-then-hash tie-break of §3.4, which
  is a selection among bft-valid tips this tree does not hold: the decided chain is linear here.
  When no decided block qualifies, the template repeats the parent block's own `context_bft`,
  which always does; reverting to the null pointer would break the Extension rule.
- Block templates lag BFT decisions. Time-accelerated and realtime tests show miners producing
  two consecutive PoW blocks with the same fat pointer, each of which adds a block of finality
  lag (§3.4). Any rule keyed to finalization at exactly `σ + 1` below the tip misses those
  blocks.
- The Extension rule is implemented by
  `new_network::bft::admit_fat_pointer`, including its defer/reject
  distinction.

### 6.3 State-finalization and fork-choice policy

Committing up to `fin` leaves the non-finalized state holding only chains that contain it, so a
higher-score conflicting chain cannot become canonical. This locally enforces a finalized-prefix
activation policy; highest-work fork choice does not impose that rule. The test
`crosslink_pow_follows_the_heaviest_chain_until_fin_moves_to_the_decided_branch` documents the
behavior: a decision alone moves nothing, and the floor appears only once `fin` does.

Zebra Crosslink names separately:

- protocol `local_finalized_tip` (`fin`), which under sticky fork choice is also the Zebra
  policy floor `canonical_finalized_tip` (§2, §4.3); and
- the finalized tip of the database, the higher of `fin` and the reorg-depth commit.

### 6.4 Unbounded finality gap

Nothing in consensus bounds the finality gap or restricts which transactions a block far past
the snapshot may carry. This follows from omitting Stalled Mode (§3.3). It has two practical
consequences:

- The diagnostic warning at a hardcoded gap is the only signal of a long finalization stall.
  Any response to one, such as alerts, wallet warnings, or operator action, is outside
  consensus.
- A best chain that has forked below `fin` (§3.5) can carry ordinary spending transactions for
  as long as it dominates. Under highest-work fork choice nothing limits that activity. Sticky fork
  choice keeps a node off such a branch (§4.3).

### 6.5 Client exposure and API semantics

There is no checkpoint/recency sync condition on client exposure. Before the Crosslink marker
exists, finality RPCs now report no value rather than silently exposing the legacy reorg-depth
fallback; `get_tfl_final_block_hash` and `get_tfl_final_block_height_and_hash` return `null`,
and the block- and transaction-finality methods collapse their error to `null` as well.
Existing GUI and RPC surfaces still conflate raw tip, confirmation, and finalization instead of
defining each endpoint's contract. What these methods return once the marker does exist is `fin`
itself.

### 6.6 Ordering and notification

- The visible marker advances, and the `fin` watch channel's subscribers are notified, only
  after the commit it names has succeeded (§5.2).
- `bft_final_snapshot` advances without any commit, and nothing outside `zebra-state` reads it,
  so a decision is not visible as finality until `fin` reaches it (§5.1).

### 6.7 Placement

Zebra Crosslink keeps finality state in `zebra-state` (§7.1). The decided bft-chain, the
`tenderlink` engine, the admission check, `fin` and the persisted chain are all there now
(§5.5); what remains of the placement divergence is smaller:

- The decided bft-chain is held in memory as well as in the database, and every reader takes the
  in-memory copy; the database is read only at startup (§5.5).
- The GUI reaches `fin` and the bft-chain as a crate-level import rather than through the state
  service, which is the move of §7.2.

## 7. Names and consumer contracts

This section is Zebra Crosslink. The protocol names encode their definitions:

| protocol quantity | value identifier | optional newtype |
|---|---|---|
| `bc_best` | `bc_best_tip` | `BcBestTip` |
| `candidate(H)` | `finalization_candidate` | `FinalizationCandidate` |
| `fin` | `local_finalized_tip` | `LocalFinalizedTip` |
| `bft_final_snapshot` | `bft_final_snapshot` | `BftFinalSnapshot` |

The database's finalized tip has a name distinct from `fin` (§6.3). The legacy reorg-depth
value keeps a name that says it is a reorg-depth marker, not Crosslink finality.

### 7.1 Where finality state lives

Finality state is chain state. The quantities of §2 are computed from blocks the node holds —
`fin` from its own history of them (§3.2) — and every consumer of one needs the bc-chain as it
stood at the same instant. Zebra Crosslink keeps all of it in `zebra-state`, beside the finalized
database and the non-finalized state, reachable without an asynchronous call:

- `fin` is a column of the finalized database, written in or after the batch that commits the
  block it names (§8.1).
- The decided bft-chain — its blocks, their fat pointers, and the proposal signatures that
  accompany them — is stored the way PoW blocks are stored, in the same database.
- `LF(H)`, `snapshot(LF(H))`, `candidate(H)`, `bft_final_snapshot` and the Last Final Snapshot test
  are computed from those two by the code that also holds the chains they are compared against.
- The validator set is derived from bonds on the chain the decided TFC names, by the same
  function that computes the finalized aggregate (§7.3).

`Π_bft` is not chain state. The `tenderlink` crate owns the vote rounds, the message transport,
and the rule that a height decides before the next one starts; none of that is a function of the
chain, and it stays where it is. It reaches its host through the arguments of
`tenderlink::entry_point`, which are the whole interface:

| argument | what the host answers with |
|---|---|
| `propose_closure` | a bft-proposal built from the host's `bc_best`, or nothing (§3.4) |
| `validate_closure` | a verdict on a proposed TFC, or `Indeterminate` with the block it still needs |
| `check_vote_closure` | whether the host votes for a valid bft-proposal at this moment: its snapshot is in the host's `bc_best` at depth `σ` or more |
| `push_block_closure` | acceptance of a decision, answered with the roster and vote namespace for the next height |
| `peer_cmd_closure` | the peer addresses of the current roster |
| `bft_access_closure` | a copy of round state for display; it decides nothing |

Four of the six need the bc-chain: a proposal is the σ-block tail of `bc_best`, validation is
Tail Confirmation and Linearity against the chains the node holds, a vote goes to a snapshot
that is `σ` deep in `bc_best`, and the roster is the bonds at a PoW block. The host side therefore belongs in `zebra-state`, which already depends on
`tenderlink` and already runs its transport (`tenderlink::stp`, `tenderlink::native_sockets`)
for PoW block propagation. Nothing sits between the two: a crate that relays between `tenderlink`
and `zebra-state` can only reintroduce the boundary that makes these quantities race.

The closures stay asynchronous, because `tenderlink` awaits them. What moves is the side of the
boundary the reads happen on: a closure sends one message to the block writer and awaits one
reply, and every chain read behind that reply is local and synchronous. There is no path back
out, so there is no lock ordering to respect (§6.7). **Current tree:** this is how the five
closures are built, in `BftRunner`.

Finality state is chain state, and there is one chain state. When the depth commit and
`bft_final_snapshot` come to lie on different branches, the node drops BFT rather than open a
second (§4.3).

**By fate.** What the Crosslink service crate held is four kinds of thing, and only the first is
irreducible. The moves marked "moved" are done (§5.5); the rest are ahead:

| current tree | fate |
|---|---|
| `tenderlink` and its `entry_point` interface | unchanged; `zebra-state` constructs the five closures |
| `bft_blocks`, `bft_block_hash_to_height`, `fat_pointer_to_tip`, `finalizers_at_current_height` | moved: `BftChain` in `new_network::bft`, still in memory rather than in the database |
| `latest_final_block` | gone: split into `BftChain::bft_final_snapshot` and `fin` in `new_network::fin`, the latter with one writer, the §3.2 update rule and a database row (§5.1) |
| `propose_new_bft_block`, `BftRunner::validate`, `handle_new_decided_bft_block`, `call_from_state_to_crosslink_to_ask_about_fat_pointers` | moved: `BftRunner::{propose, validate, store_decision}` and `admit_fat_pointer`, each reading one consistent view on the writer thread |
| the PoS store file | gone; its records are database rows keyed by BFT height, and the roster is recomputed from bonds rather than stored |
| `TFLServiceInternal`, `tfl_service_main_loop`, `TFLServiceHandle`, the tower service over `TFLServiceRequest`, and the reentrancy constraint it imposes | the reentrancy constraint is gone; the rest die; every finality arm is answered by the state service or by a channel it publishes |
| the wallet, faucet and staking arms | survive as calls rather than as a service: they relay to the `wallet` crate and read no finality quantity |
| `viz2.rs` | survives as a view over the state service and a published diagnostic snapshot, holding no state of its own; where it lives is a packaging question |
| `test_format.rs` and `force_feed_pos` | survive as test support beside the tests they drive; injection is a message to the block writer |

Once the moves above are done, what remains holds no finality state and sits on no consensus
path, so where it lives is a packaging question and not a finality one. The GUI feed is the
largest such piece, and it is a view in the sense of the §7.2 table: it reads the state service
and the published round-state snapshot, answers the renderer's requests from them, and is free to
lag or to be absent without any consequence for consensus.

### 7.2 Consumer contracts

No protocol view lies between the best tip and the finalized tip, so no protocol quantity is a
default for "confirmed" presentation. Each consumer needs a contract:

| consumer or endpoint | value | contract or unresolved work |
|---|---|---|
| raw best-tip display | `bc_best_tip` | current fork-choice result |
| confirmed display | `bc_best_tip` at a stated confirmation depth | `Π_bc` confirmation only; can be an ancestor of `local_finalized_tip`, or conflict with it after a Prefix Consistency failure (§3.3); never present it as final |
| final display | `local_finalized_tip` | node-local monotone view |
| `get_tfl_final_block_hash` and `get_tfl_final_block_height_and_hash` | `local_finalized_tip` | no value before the first `fin`; the exposure condition of §3.5 is an `@Todo` |
| block status | `local_finalized_tip` and `bc_best_tip` | `Finalized` if the block is an ancestor of or equal to `local_finalized_tip`; `InBestChain { confirmations }` if it is on `bc_best` above that; `NotInBestChain` otherwise, including unknown blocks |
| transaction status | status of the block containing it | the block status of its mined block under the same three states; a mempool transaction has no block status |
| finality-change notifications | `local_finalized_tip` transitions | sent after `fin` is persisted; the exposure condition of §3.5 is an `@Todo` |
| visualization paging | operational paging cursor | do not overload a finality value merely to bound a window |
| canonical state activation | `fin` | sticky fork choice floor (§4.3) |
| physical database status | database finalized tip | higher of `fin` and the reorg-depth commit; never reported as Crosslink finality |
| staking rewards | every PoW block | paid on every block; never depends on `fin` |
| validator roster and slashfork membership | bonds at `snapshot(B_{H−1})` | objective; see below |
| block-template BFT context | newest qualifying decided TFC | the Last Final Snapshot test is the one PoW block admission runs, so a template never carries a certificate its own chain would refuse (§6.2) |
| BFT round diagnostics | `tenderlink` round state | display only; a published snapshot, never an input to consensus |
| visualization feed | `bc_best_tip`, `local_finalized_tip`, the decided bft-chain, round diagnostics | a view: it holds no state and decides nothing |
| wallet, faucet and staking commands | none of the above | not finality; they relay to the `wallet` crate |

Every row is served by `zebra-state`: a read request against the finalized database and the
non-finalized state, or a watch channel published beside the existing chain-tip channels. No row
is served by a component that keeps its own copy of the value (§7.1). Block and transaction
status read `fin` and the best chain together, so they cannot report two different moments.

**Current tree.** Every row keyed on `local_finalized_tip` is served by a `ReadStateService`
request, except the GUI's, which still reaches `fin` as a crate-level import (§6.7). The
finality RPCs return no value while `fin` is unset. `TFLBlockFinality` carries no confirmation
count with its middle state, because the count would change the test format.

### 7.3 Consensus-sensitive roster and slashfork inputs

The validator roster, voting power, and slashfork-driven membership changes are
consensus-sensitive. They must not read node-local `fin` unless there is a proof that every
validator derives the same value at the same BFT height. Prefix compatibility between honest
`fin` values is insufficient.

The two quantities are separate:

- **Canonical ledger state** is selected by sticky fork choice with floor `fin` (§4.3).
- **The validator set for BFT height `H`** (roster, voting power, and slashfork-driven
  membership) is read from the bonds at `snapshot(B_{H−1})`, where `B_{H−1}` is the decided
  TFC at height `H − 1`. `Π_bft` agreement fixes `B_{H−1}`, its snapshot is a function of
  its `headers_bc`, and the bonds at a PoW block are a function of that block's ancestry, so every
  validator that has those blocks derives the same set. `terminated_finalizers_at` takes the
  height of the same block.

`snapshot(B_{H−1})` generally lies above `fin`, because `candidate(H) ⪯ snapshot(LF(H))` and
`fin` advances only once a PoW block citing the TFC is best. It need not lie on `bc_best`
at all, and can stay off it until `bc_best` reaches the reorg depth past the fork (§2, §4.3). Its
bonds are therefore read from the chain leading to `bft_final_snapshot`, which the node syncs and
stores independently of its best chain, as a non-finalized chain carrying its aggregated stakes
per block. Once that chain forks below the depth commit the node drops BFT and reads no further
roster (§4.3). The aggregate at a block is the same function
whichever side of a finalized tip the block is on, so a block committed later yields the
identical row. An honest validator has downloaded that chain while validating `B_{H−1}` (§3.4).

Validation on that chain is interdependent but well-founded. Validating TFC `B_H` needs
the validator set from the bonds at `snapshot(B_{H−1})` and the PoW blocks under `B_H.headers_bc`;
validating those PoW blocks needs the TFCs their fat pointers cite, all of which were
decided before them. Processing decisions in BFT height order, each after the PoW blocks up to its
headers, satisfies every dependency.

## 8. Implementation status and pitfalls

This section records the current-tree facts that further work starts from.

**Current tree.** The final-block accessor returns only the stored Crosslink value and never
substitutes the legacy reorg-depth marker; `tfl_reorg_final_block_height_hash` and
`tfl_final_block_height_hash_pre_locked` no longer exist. Before Crosslink produces a value,
finality queries return `None`. There is no test harness for these RPC methods, so the absent
and present cases are covered at the `ReadStateService` request level, by
`crosslink_finality_reads_before_and_after_the_first_decision`; a JSON-RPC harness remains
separate work. `fin::advance` publishes every marker write on the `fin` watch channel, after
state commitment.

**Current tree.** `fin` is computed by `candidate(bc_best)`, moved only where the best chain
changes, held where the candidate regresses, and persisted, so it is the protocol quantity and
`local_finalized_tip` is an accurate name for it. Its readers reach it through the state service
(§7.2), except the GUI's (§6.7). What is left is the hazard record a refused switch should leave
(§6.1).

### 8.1 Implementation pitfalls

These are current-tree facts, and they hold for any change to how the marker is derived,
stored, or consumed.

- **The derivation has one accessor.** `BftBlock::snapshot_block_hash` is the only place
  `parent(headers[0])` is computed. `BftRunner::store_decision`, the BFT validation path,
  the restore path and its replay watermark `prev_finalized_bc_height`,
  `test_format.rs`, and `viz2.rs` (both the live viz response and `VizScene`) read it, and the
  finality-diagram tests in `zebrad/tests/crosslink.rs` and `viz2::scene_tests` assert marker
  positions derived from it. A second derivation makes the node, the GUI, and the tests
  disagree about which block is final.
- **The roster is a function of a block, not of committing it.** `BftChain::roster`
  is filled from `FinalizedState::db::aggregated_stakes` at `snapshot(B_{H−1})`, on the decide
  path and on the restore path alike, and `terminated_finalizers_at` takes that same
  block's height. Nothing reads stakes from the reply to `handle_crosslink_finalize`, which
  returns the hash alone, so the roster does not depend on a decision and a commit being one
  event. The read answers on either side of the finalized tip: `Chain` carries the aggregate per
  block, appended by `Chain::push` beside `bond_rewards` and `finalizer_commissions` and popped
  with them, from the same function `prepare_aggregated_stakes_batch` uses, so a block held only
  in the non-finalized state yields the row the database will hold once it commits. A block on
  no chain the node holds is the case in which the node drops BFT (§4.3).
- **The BFT genesis snapshot is the bootstrap roster height.** `build_bootstrap_genesis` gives
  the genesis TFC the `σ` headers above `BftBootstrap::FromChain`'s `roster_height`, so
  the one derivation every TFC uses puts its snapshot at `roster_height`, and the roster
  for BFT height 1 is the aggregated stakes there.
- **A derivation change is a network-wide consensus change.** Nodes running two derivations
  disagree on the finalized block and on the roster. Databases written under the old derivation
  are deleted, not migrated. A stored decision holds the `BftBlock`, the fat pointer and the
  proposal signatures; restore recomputes both the roster and the replay watermark
  `prev_finalized_bc_height` from each stored block's snapshot, so an old database loaded by new
  code yields rosters that disagree with the stored votes, which travel by roster index.
- **`fin` moves only forward.** `candidate(bc_best)` falls below `fin` after a benign reorg
  (§3.2), and `WriteBlockWorkerTask::handle_crosslink_finalize` returns success for a hash the
  database already holds, so a caller that stored whatever it committed would move `fin`
  backwards. The `fin ⪯ N` check is at the caller, in `crosslink_update_fin`; `fin::advance`
  aborts on a regression rather than recording one.
- **`fin` is written no earlier than its commit.** A persisted `fin` above the finalized tip can
  name a block that was only in non-finalized state, which does not survive a restart. Writing
  `fin` in the commit's batch, or after it, keeps `fin` at or below the finalized tip.
- **The database finalized tip is not `fin`.** Past `MAX_BLOCK_REORG_HEIGHT` of lag it is the
  reorg-depth commit. RPC, GUI, and notification readers take the persisted `fin`.
- **Last Final Snapshot constrains block templates.** A template must cite a TFC whose
  snapshot lies on the template's parent chain, or the mined block is invalid (§6.2).
- **Tail Confirmation needs the headers, not the blocks.** Validation checks all `σ` carried
  headers' linkage and proof of work, and requires only the snapshot to be held (§3.4).
  Requiring the top block was a sync deadlock: a decided TFC whose tail bc later orphaned
  could never be validated by a catching-up node once every peer had pruned the orphan, and every
  PoW block citing it stayed deferred.
- **A `σ` window is a chain.** Enforcing Tail Confirmation invalidated a fixture in
  `crosslink_test_basic_finality` that predates it: a window taken as a slice of a block list
  that holds a fork carried two siblings rather than a chain. Any test that builds a certificate
  from a slice has to take its blocks from one branch.
- **Reward logic has three copies.** `Chain::push` with `update_bonds_with_pos_issuance`,
  `fixup_aggregated_stakes` in `stake_fixup.rs`, and the wallet projection in `lib.rs` must
  change together (§5.4).
- **Header order is enforced by validation, not by the type.** `BftBlock::new` checks only the
  header count, and deserialization checks nothing. Code that reads `headers[0]` as the deepest
  header is sound only for a block that `BftRunner::validate` has passed.
- **`NonFinalizedState` holds less than the finalized chain needs.** It lives in memory, it drops
  the lowest-work chain past `MAX_NON_FINALIZED_CHAIN_FORKS` (10), and it drops chains that do
  not contain the finalized tip, including those forking below a reorg-depth commit. The chain to
  `bft_final_snapshot` must survive the first two. Its BFT decisions are database rows beside the
  bc-chain (§7.1), and the chain holding `bft_final_snapshot` is exempt from the lowest-work
  pruning and is restored by the non-finalized backup. A fork below the depth commit is where the
  node drops BFT (§4.3).
- **A conflict below the depth commit is a resync; a deep snapshot with no conflict is not.** The
  Wall of Death (`410d99ed`) was the second: a decision's snapshot lay on the committed chain,
  deep, and the roster could not be read there, so a node that had mined past it could never
  resume BFT. Storing aggregated stakes per committed block fixed that. A snapshot on a branch
  that forks below the committed tip is different: the node does not hold that branch and cannot
  take it, so it drops BFT and its operator resyncs (§4.3).
- **No switch is deeper than `MAX_BLOCK_REORG_HEIGHT`.** The wallet's `REWIND_DISTANCE` and
  `CHECKPOINTS_N` derive from that constant, and the node drops BFT rather than reorganize past
  it (§4.3).
- **A switch onto the finalized chain replaces bond state.** Bonds tracked along that chain while
  it was a side chain must agree with what the chain produces once it becomes `bc_best`; one
  implementation of the bond update serves both (§5.4).
- **The decided bft-chain is stored in the finalized database, without its roster.** The rows
  carry the block, the fat pointer and the proposal signatures; restore recomputes each height's
  roster from the bonds at that height's snapshot. Storing the roster instead would be the second
  derivation the first bullet of this list warns against: a roster that disagreed with the stored
  votes would re-index every one of them through seats that never voted (§5.5).
- **`MAX_BLOCK_REORG_HEIGHT` is asserted against the bootstrap gap.**
  `ZcashCrosslinkParameters::bootstrap_is_valid` requires
  `activation_height − roster_height > MAX_BLOCK_REORG_HEIGHT`, and a `const _: () = assert!` on
  `PROTOTYPE_PARAMETERS` checks it while compiling. The prototype gap is 1,728 blocks, so raising
  the constant to that or beyond stops the workspace building until the bootstrap heights move with it.
- **Aborts kill the node.** The build uses `panic=abort`. The decide path unwraps
  `block_height_from_hash` on the decided header, so a decided block whose header is unknown to
  state terminates the process, as does every `assert!` on that path.
- **`fin` is a time series, not a function of the tip (§3.2).** Recomputing it from
  `candidate(bc_best)` after a restart reproduces only the current candidate, which is why `fin`
  is persisted.
- **Zebra's depth commit is a second floor.** Blocks deeper than
  `MAX_BLOCK_REORG_HEIGHT` on the best chain are written to the finalized database
  regardless of `fin` (§4.3, Implementation in Zebra), and a fork-choice rule above `fin`
  operates only within that window. Nothing reaches past it: a decision that would need to is
  the one the node drops BFT over.
- **The `+40` candidate clamp breaks honest proposal (§6.2).** It stays, as a design heuristic
  outside the specification (§3.4). With it, this node's own proposals advance the snapshot by at most 40 PoW blocks; other
  proposers may advance it further, and the commit, the roster lookup, and
  `terminated_finalizers_at` handle steps of any size.
- **Block status never reports `bft_final_snapshot` as finalized.** A block at or below
  `bft_final_snapshot` but above `local_finalized_tip` is `NotYetFinalized` or `CantBeFinalized`,
  because `fin` is the view Assured Finality covers (§2).
- **`σ` comes from `ZcashCrosslinkParameters`.** The GUI's `apply_viz_op` hardcodes it as
  `TMP_SIGMA`, which matches only while `PROTOTYPE_PARAMETERS` is unchanged.
- **Last Final Snapshot is testable only because deciding no longer commits.** A violation needs
  a block whose ancestry omits the snapshot of the TFC it cites, which needs that snapshot
  to survive on a branch the block is not on. While the decide path committed every snapshot as
  it was decided, the state collapsed onto that branch and refused forks below it, so such a
  block was refused for the wrong reason before it could be offered. The test is
  `crosslink_reject_pow_block_citing_a_snapshot_off_its_own_chain`. The rule is what makes the
  σ carried headers confirmations of the admitting chain. Linearity and Tail Confirmation are
  tested, in
  `crosslink_reject_pos_block_that_regresses_the_snapshot`,
  `crosslink_reject_pos_block_with_lt_sigma_headers` and
  `crosslink_reject_pos_block_with_unlinked_headers`.
- **Crosslink node tests and the visualizer.** Every `zebrad` build carries the GUI and opens
  its window when there is a display, unless `--headless` is passed. The node tests in
  `zebrad/tests/crosslink.rs` run headless unless `ZEBRA_TEST_GUI` is set to something
  non-empty.

## 9. Maintenance

Every current-tree statement describes the monolith tree this document ships with. Code can move without this file being updated, so re-check the cited symbols before
using this document to plan changes.
