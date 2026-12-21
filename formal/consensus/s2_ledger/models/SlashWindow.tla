---------------------------- MODULE SlashWindow ----------------------------
EXTENDS Slashing
VARIABLES period, width, delay, u, w
vars == <<period, width, delay, u, w>>
P == [period |-> period, window |-> width, delay |-> delay]
A == 4 * period
Start == A - Window(P)

Init == /\ period \in 1..8 /\ width \in 1..period
        /\ delay \in (width + 1)..(width + 3)
        /\ u \in (2 * period)..A /\ w \in u..(A + period)
Next == UNCHANGED vars

\* The earliest x gives the most time to exit. W1 only gets easier
\* for a later x. The block immediately BEFORE the window is safe too:
\* a bond cannot finish that block active if it unbonded in the block.
Safety == NoEarlyExit(P, A, Start, u, w)
OneEarlier == CanExit(P, Start - 1, u, w) => w >= A

\* With D < P and delay D+1 the day before the gap can still be used
\* for unbonding, if the bond is active one block before that day ends.
Witness ==
    LET earliest == Start - 1 + delay
        withdrawal == IF earliest < A - period THEN A - period ELSE earliest
    IN (width < period /\ delay = width + 1) =>
          /\ CanExit(P, Start - 2, Start - 1, withdrawal)
          /\ withdrawal < A

\* Check single-block visits on either side of both window boundaries.
Edges ==
    LET seen == u >= Start /\ u < A
        moved == u > Start /\ u < A
    IN \A active, left \in BOOLEAN :
          LET event == [height |-> u, delegated |-> active, left |-> left]
          IN Exposed(P, A, <<event>>) = ((active /\ seen) \/ (left /\ moved))
=============================================================================
