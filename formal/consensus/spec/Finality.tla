----------------------------- MODULE Finality -----------------------------
EXTENDS Naturals, Sequences

\* # Fork choice and local finality
\*
\* These predicates judge observations of one node. Both the bounded models
\* and Rust trace replays supply their own observations. No fixed tree,
\* confirmation depth, activation heights or fault policy belongs here.
\*
\* A chain is a nonempty sequence of distinct block hashes, oldest first.
\* Equality of hashes identifies a block. "-" denotes an absent value.
\* Ancestry includes equality. With a common root and valid parent links,
\* membership of a block means membership of its entire prefix.
Contains(chain, block) ==
    \E i \in 1..Len(chain) : chain[i] = block

\* ## F1. State invariant
\*
\* Whenever fin exists, the best chain must contain it. The tip itself
\* counts. For this check a suffix reaching the height of fin suffices.
\* Callers check this predicate only for a defined fin.
FinalizedPrefix(bestChain, fin) ==
    Contains(bestChain, fin)

\* ## F2. Select a tip using the previous fin
\*
\* Compare the incumbent with one newly eligible chain. Both paths start
\* at the same root. The incumbent already respects the finality floor.
\* Zcash fork choice supplies preferIncoming, including its tie policy.
\* The reorganization may replace at most limit blocks of the incumbent.
BestChain(old, incoming, preferIncoming, fin, limit, selected) ==
    LET allowed == Len(old) <= limit \/ Contains(incoming, old[Len(old) - limit])
        switch == /\ preferIncoming
                  /\ fin = "-" \/ Contains(incoming, fin)
                  /\ allowed
    IN selected = IF switch THEN incoming[Len(incoming)] ELSE old[Len(old)]

\* ## L3. Initialize on the chain that F2 selected
\*
\* For chain-derived activation, blockAtH1 is the selected chain's ancestor
\* at roster height h1. On first reaching h2, use that exact block.
\* Through the initial period, replacing the activation block preserves fin.
\* This check ends before the first update under L1.
InitialFinality(bestHeight, h2, blockAtH1, previous, fin) ==
    IF previous # "-" THEN fin = previous
    ELSE IF bestHeight < h2 THEN fin = "-"
    ELSE /\ blockAtH1 # "-"
         /\ fin = blockAtH1

\* ## B1. The newest decided TFC names its snapshot by the parent hash of
\* its first carried PoW header. For chain-derived genesis this is h1.
\* The chain reader and the published tip must identify the same block,
\* even if it is off the best chain. Compare exact hashes.
SnapshotMatches(newestTFC, firstParent, chainSnapshot, publishedTFC, publishedSnapshot) ==
    /\ chainSnapshot = firstParent
    /\ publishedTFC = newestTFC
    /\ publishedSnapshot = firstParent

\* ## When can the node follow BFT?
\*
\* Compare both paths at the last block the node cannot replace, or
\* at the required block itself if it is older. Exactly limit is allowed.
BeyondLimit(best, path, limit) ==
    IF Len(path) = 0 \/ Len(best) <= limit THEN FALSE
    ELSE LET floor == Len(best) - limit
             i == IF Len(path) < floor THEN Len(path) ELSE floor
         IN best[i] # path[i]

\* Use the node's evidence before checking its response. The applied
\* snapshot path (B1) stays distinct from the path to a block confirmed
\* for a pending decision. A fetch request supplies no confirmed path.
\* A previous stop survives restart until the node resynchronizes.
BlockingBlock(best, bft) ==
    IF bft.prior # "-" THEN bft.prior
    ELSE IF BeyondLimit(best, bft.path, bft.limit) THEN bft.path[Len(bft.path)]
    ELSE IF BeyondLimit(best, bft.confirmed, bft.limit)
         THEN bft.confirmed[Len(bft.confirmed)]
         ELSE "-"

\* TRUE includes waiting for a missing block. Each proposal still has
\* to pass the voting rules. The observed stop flag is an output of B4.
CanFollowBFT(best, bft) ==
    BlockingBlock(best, bft) = "-"

\* ## L1. Advance an initialized marker while B4 does not apply
\*
\* A valid cited snapshot lies on the selected chain. Its common ancestor
\* with the block sigma steps behind the tip is the earlier of the two.
\* Return its one-based position, counting the root as the first block.
Candidate(chain, snapshot, sigma) ==
    LET cited == CHOOSE i \in 1..Len(chain) : chain[i] = snapshot
        buried == IF Len(chain) > sigma THEN Len(chain) - sigma ELSE 1
    IN IF cited <= buried THEN cited ELSE buried

\* Use the actual selected chain even when selection itself was incorrect.
\* Only a change of tip with a citation can advance fin. If the candidate
\* does not extend the old marker, retain it. This checks the marker only.
LocalFinality(oldTip, chain, snapshot, sigma, before, after, bft) ==
    IF ~CanFollowBFT(chain, bft) THEN after = before
    ELSE IF oldTip = chain[Len(chain)] \/ snapshot = "-" THEN after = before
    ELSE LET n == Candidate(chain, snapshot, sigma)
             extends == Contains(SubSeq(chain, 1, n), before)
         IN after = IF extends THEN chain[n] ELSE before

\* ## B2. Local finality is a prefix of BFT finality
\*
\* The path ends at the newest held TFC's snapshot. Under agreement and
\* Linearity every earlier citation is on this path. L3 starts there and
\* L1 can advance at most to the cited snapshot. B4 preserves that bound.
\* Compare hashes, including after the node has discarded the branch.
FinalizedAncestor(fin, path) ==
    fin = "-" \/ Contains(path, fin)

\* ## R1. Reorganization below the newest decided snapshot
\*
\* Both paths include their tips. While best excludes the decided snapshot,
\* the host cannot offer a successor from best. A citation and its L1
\* candidate must stay on the common prefix, as must any existing fin.
\* "-" means absent. A null pointer supplies no candidate.
ReorgBound(best, path, cited, sigma, fin, offered) ==
    IF Len(path) = 0 THEN TRUE
    ELSE ~Contains(best, path[Len(path)]) =>
        /\ offered = "-"
        /\ fin = "-" \/ (Contains(best, fin) /\ Contains(path, fin))
        /\ IF cited = "-" THEN TRUE
           ELSE /\ Contains(best, cited)
                /\ Contains(path, cited)
                /\ Contains(path, best[Candidate(best, cited, sigma)])

\* ## B3. Retain the decided branch and seek missing inputs
\*
\* Keep the applied snapshot, its aggregate and the bonds on its path.
\* While waiting for a pending decision's missing input, queue the fetch.
RetainsDecision(best, bft, held, aggregate, required, bonds, missing, queued) ==
    CanFollowBFT(best, bft) =>
        /\ missing => queued
        /\ Len(bft.path) > 0 =>
            /\ held
            /\ aggregate
            /\ \A i \in 1..Len(required) : Contains(bonds, required[i])

\* ## B4. Stop BFT at an irreversible conflict
\*
\* Check the stop and its recorded cause. Preserve fin even on the step
\* that first discovers the conflict. The PoW tip may keep moving.
StopsAtLimit(best, bft, record, stopped, task, decided, before, after) ==
    /\ record = BlockingBlock(best, bft)
    /\ IF CanFollowBFT(best, bft) THEN ~stopped
       ELSE stopped /\ ~task /\ ~decided /\ after = before

\* One writer interval contains local signatures, transport handoffs
\* and the moment B4 shut both off. Work may finish before Stop. No
\* output may follow it, even in that interval or during a restart.
\* Transport delivery of an earlier handoff is outside this boundary.
NoOutputAfterStop(best, bft, boot, outputs) ==
    IF bft.prior # "-" THEN outputs = IF boot THEN <<"Stop">> ELSE <<>>
    ELSE IF CanFollowBFT(best, bft) THEN ~Contains(outputs, "Stop")
    ELSE /\ Len(outputs) > 0
         /\ outputs[Len(outputs)] = "Stop"
         /\ ~Contains(SubSeq(outputs, 1, Len(outputs) - 1), "Stop")

\* ## L2. Publish and recover a marker
\*
\* Compare the whole stored value (height and hash in Rust). A reader or
\* subscriber may observe a new marker only after it is durable.
StoredBeforeReport(durable, reported) ==
    /\ reported # "-"
    /\ reported = durable

\* Restart recovers the last committed value even if the node stopped
\* between committing it and reporting it.
KeptAcrossRestart(committed, restored) ==
    restored = committed
===========================================================================
