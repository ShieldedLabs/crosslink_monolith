--------------------------- MODULE RepairClock ------------------------------
EXTENDS RepairWindow
CONSTANT MaxGap, Deadline
ASSUME MaxGap > 0 /\ Deadline > 0
VARIABLES wall, gap
clockVars == <<route, need, elapsed, evaluated, offered, admitted, verified,
               processed, stage, exchange, lost, wall, gap>>
ClockInit == Init /\ wall = 0 /\ gap = 0
\* Time units are abstract. The premise bounds the gap between complete
\* service opportunities, including transport, admission, verification and
\* processing availability. It is not established by this finite model.
Delay == /\ (gap < MaxGap - 1 \/ Fault = "UnboundedDelay")
         /\ wall' = wall + 1 /\ gap' = gap + 1
         /\ UNCHANGED vars
Service == /\ Next /\ wall' = wall + 1 /\ gap' = 0
ClockNext == \/ /\ wall < Deadline /\ (Delay \/ Service)
             \/ /\ wall = Deadline /\ UNCHANGED clockVars
ClockSpec == ClockInit /\ [][ClockNext]_clockVars
\* No request renewal can reset wall; the deadline belongs to the pair.
ByDeadline == wall = Deadline => Satisfied
=============================================================================
