----------------------------- MODULE Finality -----------------------------
EXTENDS Naturals, Sequences

\* # Fork choice and local finality
\*
\* C2 compares updates and C3 compares histories across nodes.
\* The models and replays supply their own observations. No fixed tree,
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

\* ## S1. Report exactly the finalized prefix
\*
\* finalized is the path from genesis through fin, including both ends.
\* It is empty before fin exists. Only the answer "Finalized" asserts finality.
ReportsFinal(query, finalized, answer) ==
    (answer = "Finalized") <=> Contains(finalized, query)

\* ## S2. Consensus results are independent of the node's local fin
\*
\* Compare two computations under the same network parameters. The input
\* is the exact previous TFC for the next roster, or the exact PoW block
\* for ledger validation. Its hash identifies its ancestry. Neither fin
\* nor the local best tip is part of that input.
SameConsensusInput(a, b) ==
    /\ a.kind = b.kind
    /\ a.input = b.input

\* Compare all stages, since two different checks could still lead to
\* the same final balance. This tests observable independence. A read of
\* fin that never affects an output needs a separate code review.
ConsensusIndependent(a, b) ==
    SameConsensusInput(a, b) =>
        CASE a.kind = "Roster" ->
                 /\ a.snapshot = b.snapshot
                 /\ a.stakes = b.stakes
                 /\ a.eligible = b.eligible
                 /\ a.voters = b.voters
          [] a.kind = "Block" ->
                 /\ a.rewards = b.rewards
                 /\ a.actions = b.actions
                 /\ a.withdrawals = b.withdrawals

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
\* prior remembers the established conflict across restarts of this
\* database, even when the attempt to store its hash failed.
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

\* ## C1. One proof-of-work chain cites one path of TFCs
\*
\* path runs from genesis to the last cited TFC. Compare identities, not
\* heights. Null ("-") may precede a citation. Repeats and skips are legal.
CitationsOnOnePath(cites, path) ==
    \A i \in 1..Len(cites) :
        cites[i] = "-" \/
        \E k \in 1..Len(path) :
            /\ path[k] = cites[i]
            /\ \A j \in i..Len(cites) : Contains(SubSeq(path, k, Len(path)), cites[j])

\* ## C2. Other TFCs cannot affect an L1 update with the same inputs
\*
\* Compare completed updates after selection, citation resolution and B4.
\* cited is the snapshot the new tip names, or "-" for a null pointer.
\* The latest decision is deliberately absent from the list of inputs.
SameFinalityInputs(a, b) ==
    /\ a.before = b.before
    /\ a.oldTip = b.oldTip
    /\ a.best = b.best
    /\ a.cited = b.cited
    /\ a.sigma = b.sigma
    /\ a.stopped = b.stopped

HoldingsIndependent(a, b) ==
    SameFinalityInputs(a, b) => a.fin = b.fin

\* ## C3. Finality safety under proof-of-work Prefix Agreement
\*
\* Each view records the entire best chain and the path ending at fin.
\* An empty final path means fin is undefined. Compare any two observations,
\* including different times on the same node. Equal heights are unnecessary.
Comparable(a, b) ==
    IF Len(a) <= Len(b) THEN a = SubSeq(b, 1, Len(a))
    ELSE b = SubSeq(a, 1, Len(b))

Confirmed(best, sigma) ==
    IF Len(best) > sigma THEN SubSeq(best, 1, Len(best) - sigma)
    ELSE SubSeq(best, 1, 1)

PrefixAgreement(views, sigma) ==
    \A a, b \in views : Comparable(Confirmed(a.best, sigma), Confirmed(b.best, sigma))

PowProtectsFinality(views, sigma) ==
    PrefixAgreement(views, sigma) =>
        \A a, b \in views : Comparable(a.finalized, b.finalized)

\* ## C4. One BFT chain names one path of proof-of-work snapshots
\*
\* snapshots starts with the genesis TFC. Only its immediate child may
\* repeat a snapshot. The confirmation headers are outside this sequence.
SnapshotsOnOnePath(snapshots, path) ==
    /\ CitationsOnOnePath(snapshots, path)
    /\ ~Contains(snapshots, "-")
    /\ \A i \in 3..Len(snapshots) : snapshots[i] # snapshots[i-1]

\* ## L4. Apply L1 just once for a batch of extensions
\*
\* Each citation belongs to one new tip, in order, at the end of chain.
\* markers[1] is fin before the first extension. markers[j+1] is fin
\* after the writer processes extension j. BFT stays active throughout.
\* For every contiguous batch i..j, applying L1 only at j must give the
\* same fin as processing each tip. A one-block batch checks L1 itself.
BatchEquivalent(chain, citations, sigma, markers) ==
    LET n == Len(citations)
        base == Len(chain) - n
        active == [prior |-> "-", path |-> <<>>, confirmed |-> <<>>, limit |-> 0]
    IN /\ n >= 2 /\ base >= 1 /\ Len(markers) = n + 1
       /\ \A i \in 1..n : \A j \in i..n :
            LocalFinality(chain[base + i - 1], SubSeq(chain, 1, base + j),
                          citations[j], sigma, markers[i], markers[j + 1], active)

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
\* Reopening without a marker can expose an unapplied decision or the
\* last reversible fork, one block short of losing the decided branch.
\* Hold output until the writer resolves the uncertainty. A hold is not
\* a permanent stop. A normal live node can still follow at exactly limit.
RecoveryEvidence(best, bft) ==
    \/ bft.pending # "-"
    \/ /\ ~BeyondLimit(best, bft.path, bft.limit)
       /\ BeyondLimit(Append(best, "next"), bft.path, bft.limit)

\* failed records what the trace saw. The node itself cannot consult it.
StopsAtLimit(best, bft, record, stopped, task, decided, before, after) ==
    LET cause == BlockingBlock(best, bft)
    IN /\ IF bft.failed = "-" THEN record = cause
          ELSE bft.failed = cause /\ record \in {"-", cause}
       /\ stopped => cause # "-" /\ ~bft.suspended
       /\ bft.suspended => record = "-" /\ RecoveryEvidence(best, bft)
       /\ cause # "-" => stopped \/ bft.suspended
       /\ stopped \/ bft.suspended => ~task /\ ~decided /\ after = before

\* Once a process restarts after an established conflict, it needs a
\* durable stop record or a replay hold justified by RecoveryEvidence.
RecoveryStop(bft, record, boot) ==
    boot /\ bft.prior # "-" => record = bft.prior \/ bft.suspended

\* One writer interval contains local signatures, transport handoffs
\* and the moment B4 shut both off. Work may finish before Stop. No
\* output may follow it, even in that interval or during a restart.
\* Transport delivery of an earlier handoff is outside this boundary.
NoOutputAfterStop(best, bft, stopped, boot, outputs) ==
    IF bft.suspended THEN outputs = <<>>
    ELSE IF bft.prior # "-" THEN outputs = IF boot \/ bft.wasSuspended THEN <<"Stop">> ELSE <<>>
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
