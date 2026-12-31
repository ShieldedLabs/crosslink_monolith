------------------------------ MODULE Service ------------------------------
EXTENDS Naturals, Sequences

\* Conditional receive-service model, after transport and runtime admission.
\* Two established peers, two per-peer classes, FIFO depth two. Target is the
\* second record of one class for peer 1; all records stay eligible and retained.
\* "Served" means popped for receive handling, not accepted as valid evidence.
\* A turn completes one record. The synthetic time gap between turns is at
\* most MaxGap units; no real-time gap bound is established by this model.
CONSTANTS MaxGap, AllowIdle, TargetClass
ASSUME /\ MaxGap \in Nat \ {0}
       /\ AllowIdle \in BOOLEAN
       /\ TargetClass \in {"Nonbulk", "Bulk"}

Peers == {1, 2}
Classes == {"Nonbulk", "Bulk"}
Records == {"Busy", "Target"}
TurnBound == 8
TimeBound == TurnBound * MaxGap

VARIABLES queue, cursor, nextControl, turn, completed, elapsed, served
vars == <<queue, cursor, nextControl, turn, completed, elapsed, served>>

Init ==
    /\ queue = [p \in Peers |-> [c \in Classes |->
          IF p = 1 /\ c = TargetClass THEN <<"Busy", "Target">>
          ELSE <<"Busy", "Busy">>]]
    /\ cursor \in Peers
    /\ nextControl \in [Peers -> BOOLEAN]
    /\ turn = 0
    /\ completed = 0
    /\ elapsed = 0
    /\ served = FALSE

SelectedPeer ==
    IF \E c \in Classes : Len(queue[cursor][c]) > 0
    THEN cursor ELSE 3 - cursor

SelectedClass(p) ==
    LET preferred == IF nextControl[p] THEN "Nonbulk" ELSE "Bulk"
    IN IF Len(queue[p][preferred]) > 0 THEN preferred
       ELSE IF preferred = "Nonbulk" THEN "Bulk" ELSE "Nonbulk"

Service ==
    /\ turn < TurnBound
    /\ \E p \in Peers, c \in Classes, refill \in {<<>>, <<"Busy">>},
          gap \in 0..MaxGap :
          /\ p = SelectedPeer
          /\ c = SelectedClass(p)
          /\ Len(queue[p][c]) > 0
          /\ queue' = [queue EXCEPT ![p][c] = Tail(@) \o refill]
          /\ cursor' = 3 - p
          /\ nextControl' = [nextControl EXCEPT ![p] = (c # "Nonbulk")]
          /\ turn' = turn + 1
          /\ completed' = completed + 1
          /\ elapsed' = elapsed + gap
          /\ served' = (served \/ (Head(queue[p][c]) = "Target"))

\* Negative control: a budget consumed by other work, with no receive service.
Idle ==
    /\ AllowIdle
    /\ turn < TurnBound
    /\ \E gap \in 0..MaxGap :
          /\ turn' = turn + 1
          /\ elapsed' = elapsed + gap
          /\ UNCHANGED <<queue, cursor, nextControl, completed, served>>

Stop == turn = TurnBound /\ UNCHANGED vars
Next == Service \/ Idle \/ Stop
Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ queue \in [Peers -> [Classes -> Seq(Records)]]
    /\ \A p \in Peers, c \in Classes : Len(queue[p][c]) <= 2
    /\ cursor \in Peers
    /\ nextControl \in [Peers -> BOOLEAN]
    /\ turn \in 0..TurnBound
    /\ completed \in 0..turn
    /\ elapsed \in 0..TimeBound
    /\ served \in BOOLEAN

ServiceWithinBound == completed = TurnBound => served
\* Negative control: with both peers and both classes busy, seven is not enough.
ServedBySeven == completed = TurnBound - 1 => served
OpportunityWithinBound == turn = TurnBound => served
=============================================================================
