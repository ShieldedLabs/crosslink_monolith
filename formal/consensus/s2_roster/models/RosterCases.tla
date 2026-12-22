----------------------------- MODULE RosterCases -----------------------------
EXTENDS Roster
VARIABLES a, b, c, cap, changed, decide
vars == <<a, b, c, cap, changed, decide>>

\* Exhaust stake values 0,1,2 for three keys and every positive seat count.
\* The fixture sorts by insertion, independently of the reviewed predicate.
Input == <<[key |-> 1, power |-> a], [key |-> 2, power |-> b], [key |-> 3, power |-> c]>>
RECURSIVE Insert(_, _)
Insert(m, rows) ==
    IF m.power = 0 THEN rows
    ELSE IF rows = <<>> THEN <<m>>
    ELSE IF m.power > Head(rows).power THEN <<m>> \o rows
    ELSE <<Head(rows)>> \o Insert(m, Tail(rows))
Ranked == Insert(Input[1], Insert(Input[2], Insert(Input[3], <<>>)))
Voters == [i \in (1..cap \cap DOMAIN Ranked) |-> Ranked[i]]

Init == /\ a \in 0..2 /\ b \in 0..2 /\ c \in 0..2
        /\ cap \in 1..3 /\ changed \in BOOLEAN
        /\ decide \in BOOLEAN
Next == UNCHANGED vars
Spec == Init /\ [][Next]_vars
Ranking == VotingRoster(PositiveStake(Input), <<1,2,3>>, cap, Ranked, Voters)

\* Distinguish a later change to the PoW-derived roster from the frozen one.
\* Check both accepting the right roster and detecting a substituted list.
Freeze ==
    LET observed == IF changed THEN <<[key |-> 4, power |-> 3]>> ELSE Voters
        samples == IF Voters = <<>> THEN <<>> ELSE <<Voters, observed>>
        valid == IF Voters = <<>> THEN ~decide ELSE ~changed
    IN FrozenRoster(Voters, samples, decide, observed) = valid

GenesisOnly ==
    \A h, r, signatures \in 0..2 :
        LET genesis == <<h,r,signatures>> = <<0,0,0>>
        IN /\ EmptyCertificate(h, r, signatures, genesis)
           /\ ~EmptyCertificate(h, r, signatures, ~genesis)
===========================================================================
