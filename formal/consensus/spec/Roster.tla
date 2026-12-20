----------------------------- MODULE Roster -----------------------------
EXTENDS Naturals, Sequences

\* # S2, clause 1: source of the next BFT roster
\*
\* The caller supplies the snapshot named by the TFC at height H-1. The map
\* contains stake aggregates keyed by exact PoW block hash. Each roster entry
\* is [key |-> identity, power |-> natural number]. An absent map entry is
\* unavailable. An empty sequence or entries with zero power have no stake.
\*
\* This predicate checks the source and the empty-stake carry-forward before
\* slash-fork exclusions, ordering and the active-roster cap. Those later
\* transformations are separate obligations. Neither local fin nor best is
\* an input: two nodes with the same decided TFC and stake data must choose
\* the same source even when their local views differ.
PositiveStake(roster) ==
    SelectSeq(roster, LAMBDA member : member.power > 0)

RosterSource(parentSnapshot, stakesByBlock, previous, ready, selected) ==
    IF parentSnapshot \in DOMAIN stakesByBlock
    THEN LET stakes == PositiveStake(stakesByBlock[parentSnapshot])
         IN IF stakes # <<>>
            THEN /\ ready
                 /\ selected = stakes
            ELSE IF PositiveStake(previous) # <<>>
                 THEN /\ ready
                      /\ selected = previous
                 ELSE /\ ~ready
                      /\ selected = <<>>
    ELSE /\ ~ready
         /\ selected = <<>>

\* # S2, clause 1: slash-fork exclusions (VR2, EX1 and EX4)
\*
\* Each rule names one key, its first excluded BFT height and its PoW activation.
\* A key stays excluded while any rule covers it. Only the previous TFC's
\* snapshot can end the exclusion, even when VR1 carried the stakes forward.
\* This checks membership and power before hot-key checks, ranking and the cap.
SlashEligible(height, snapshotHeight, rules, stakes, eligible) ==
    LET excluded == {rule.key : rule \in
            {r \in rules : /\ ~r.powOnly
                           /\ r.start <= height
                           /\ snapshotHeight < r.activation}}
    IN eligible = SelectSeq(stakes, LAMBDA member : member.key \notin excluded)
===========================================================================
