-------------------------- MODULE RosterReplay --------------------------
EXTENDS Roster, Naturals
CONSTANT Rows
VARIABLE row

Init == row = 1
Next == IF row = Len(Rows) THEN UNCHANGED row ELSE row' = row + 1
Spec == Init /\ [][Next]_row

\* The adapter sums block inputs independently of the recorded lookup.
\* A nonempty selection means VR1 supplied stakes. Later eligibility checks
\* may still prevent voting. Genesis can be recorded with an empty selection.
ObservedS2Roster ==
    LET r == Rows[row]
        aggregates == [s \in {r.snapshot} |-> r.expected]
    IN /\ r.source = r.expected
       /\ RosterSource(r.snapshot, aggregates, r.previous, r.selected # <<>>, r.selected)
       /\ SlashEligible(r.height, r.snapshotHeight, r.rules, r.selected, r.eligible)
       \* The v2 node uses one identity key per member. No key rotations
       \* are inferred here. The draft hot-key filter has a separate model.
       /\ VotingRoster(r.eligible, r.keys, r.cap, r.ranked, r.active)
       /\ FrozenRoster(r.active, r.installed, r.decided, r.used)
===========================================================================
