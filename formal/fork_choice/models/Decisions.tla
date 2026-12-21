----------------------------- MODULE Decisions -----------------------------
EXTENDS DecisionIndependence
CONSTANT Fault
VARIABLES event, best, fin, oldBest, oldFin, snapshot

\* A2 leads B2 in work. Both branches descend from G. A decision
\* can name A1 or B1 without admitting any new proof-of-work blocks.
Init ==
    /\ event = "Ready"
    /\ best = "A2"
    /\ fin \in {"-", "G"}
    /\ oldBest = best
    /\ oldFin = fin
    /\ snapshot = "-"

Decide(block) ==
    /\ event = "Ready"
    /\ event' = "Decided"
    /\ snapshot' = block
    /\ oldBest' = best
    /\ oldFin' = fin
    /\ best' = IF Fault = "Switch" /\ block = "B1" THEN "B2" ELSE best
    /\ fin' = CASE Fault = "Finalize" -> block
                [] Fault = "Clear" -> "-"
                [] OTHER -> fin

\* Later, a winning PoW block cites the decision. This separate step can
\* change both best and fin. F2 and L1 check the choice and depth elsewhere.
Admit ==
    /\ event = "Decided"
    /\ event' = "Admitted"
    /\ oldBest' = best
    /\ oldFin' = fin
    /\ best' = IF snapshot = "B1" THEN "B3" ELSE "A3"
    /\ fin' = snapshot
    /\ UNCHANGED snapshot

Next ==
    \/ \E block \in {"A1", "B1"} : Decide(block)
    \/ Admit
    \/ /\ event = "Admitted"
       /\ UNCHANGED <<event, best, fin, oldBest, oldFin, snapshot>>

Decision ==
    event = "Decided" => DecisionOnly(oldBest, oldFin, best, fin)
=============================================================================
