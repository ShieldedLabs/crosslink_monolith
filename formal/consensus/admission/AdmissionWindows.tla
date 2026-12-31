------------------------- MODULE AdmissionWindows -------------------------
EXTENDS Naturals, FiniteSets

\* Two authenticated sources simultaneously offer status on every poll.
\* The upstream ring may show either, both or neither. The downstream
\* inbox accepts at most one record and is drained before the next poll.
\* Study recurrent admission separately from processing and completion.
CONSTANTS Gap, Rule, RingBound
ASSUME /\ Gap \in Nat \ {0}
       /\ Rule \in {"Claim", "Clock", "First"}
       /\ RingBound \in BOOLEAN

Peers == {0,1}
Bound == 2 * Gap
VARIABLES owner, missed, waiting
vars == <<owner, missed, waiting>>
Zeros == [p \in Peers |-> 0]

Init == /\ owner \in Peers
        /\ missed = Zeros
        /\ waiting = Zeros

\* Retain the claim when its owner is absent. Other visible work may
\* borrow the place for this poll without moving the claim.
Winner(visible) ==
    IF visible = {} THEN 2
    ELSE IF Rule = "First" /\ 0 \in visible THEN 0
    ELSE IF owner \in visible THEN owner ELSE 1-owner

Poll(visible) ==
    LET winner == Winner(visible) IN
    /\ \A p \in Peers : RingBound /\ missed[p] = Gap - 1 => p \in visible
    /\ missed' = [p \in Peers |-> IF p \in visible THEN 0
                     ELSE IF missed[p] < Gap THEN missed[p] + 1 ELSE Gap]
    /\ waiting' = [p \in Peers |-> IF winner = p THEN 0
                     ELSE IF waiting[p] < Bound THEN waiting[p] + 1 ELSE Bound]
    /\ owner' = IF Rule = "Clock" \/ winner = owner THEN 1-owner ELSE owner

Next == \E visible \in SUBSET Peers : Poll(visible)
Spec == Init /\ [][Next]_vars
TypeOK == /\ owner \in Peers
          /\ missed \in [Peers -> 0..Gap]
          /\ waiting \in [Peers -> 0..Bound]
Admitted == \A p \in Peers : waiting[p] < Bound
Earlier == \A p \in Peers : waiting[p] < Bound - 1
=============================================================================
