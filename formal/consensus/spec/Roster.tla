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
HasStake(roster) ==
    \E i \in 1..Len(roster) : roster[i].power > 0

RosterSource(parentSnapshot, stakesByBlock, previous, ready, selected) ==
    IF parentSnapshot \in DOMAIN stakesByBlock
    THEN LET stakes == stakesByBlock[parentSnapshot]
         IN IF HasStake(stakes)
            THEN /\ ready
                 /\ selected = stakes
            ELSE IF HasStake(previous)
                 THEN /\ ready
                      /\ selected = previous
                 ELSE /\ ~ready
                      /\ selected = <<>>
    ELSE /\ ~ready
         /\ selected = <<>>
===========================================================================
