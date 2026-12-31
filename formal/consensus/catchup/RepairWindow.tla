-------------------------- MODULE RepairWindow ------------------------------
EXTENDS Repair
CONSTANT Fault, Losses, CheckRoute, CheckNeed
ASSUME Window > 0 /\ Losses \in Nat

VARIABLES stage, exchange, lost
vars == <<route, need, elapsed, evaluated, offered, admitted, verified,
          processed, stage, exchange, lost>>
First == IF route = "Guided" THEN "Request" ELSE "Offer"
Init ==
    /\ route \in {"Periodic", "Guided"}
    /\ need \in IF route = "Periodic" THEN {"Proposal", "Decision"}
                ELSE {"Proposal", "Decision", "NoGap"}
    /\ elapsed = 0 /\ stage = First /\ exchange = 1 /\ lost = 0
    /\ evaluated = 0 /\ offered = 0 /\ admitted = 0 /\ verified = 0 /\ processed = 0

\* One service opportunity per tick. A stage loss spends an opportunity
\* and restarts the exchange. Each successful stage preserves the binding.
\* "Offer" is complete retained evidence, not a header or a bare vote.
Success ==
    /\ stage' = CASE stage = "Request" -> IF Fault = "Expired" THEN "Done" ELSE "Evaluate"
                   [] stage = "Evaluate" -> IF need = "NoGap" THEN "Done" ELSE "Offer"
                   [] stage = "Offer" -> "Admit"
                   [] stage = "Admit" -> "Verify"
                   [] stage = "Verify" -> "Process"
                   [] OTHER -> "Done"
    /\ evaluated' = IF stage = "Evaluate" /\ Fault # "Stale" /\ Fault # "Expired" THEN exchange ELSE evaluated
    /\ offered' = IF stage = "Offer" /\ Fault \notin {"Header", "Acknowledgement", "Partial"} THEN exchange ELSE offered
    /\ admitted' = IF stage = "Admit" THEN exchange ELSE admitted
    /\ verified' = IF stage = "Verify" /\ Fault # "Unverified" THEN exchange ELSE verified
    /\ processed' = IF stage = "Process" /\ Fault # "Unprocessed"
                     THEN IF Fault = "Mixed" THEN exchange + 1 ELSE exchange
                     ELSE processed
    /\ UNCHANGED <<lost, exchange>>

Retry ==
    /\ lost < Losses \/ Fault = stage
    /\ stage' = First /\ exchange' = exchange + 1 /\ lost' = lost + 1
    /\ UNCHANGED <<evaluated, offered, admitted, verified, processed>>

Next ==
    \/ /\ elapsed < Window
       /\ elapsed' = elapsed + 1
       /\ UNCHANGED <<route, need>>
       /\ IF stage = "Done"
          THEN UNCHANGED <<stage, exchange, lost, evaluated, offered, admitted, verified, processed>>
          ELSE Success \/ Retry
    \/ /\ elapsed = Window /\ UNCHANGED vars
Spec == Init /\ [][Next]_vars
\* Reachability control. The first exchange can still be at its last
\* stage, with all the loss budget available. A loss now forces a full retry.
Last == IF need = "NoGap" THEN "Evaluate" ELSE "Process"
\* A truthful NoGap evaluation is not a useful-evidence delivery witness.
NoGapDoesNotDeliver == need = "NoGap" => ~Complete
NoWitness == ~(route = CheckRoute /\ need = CheckNeed /\ stage = Last
               /\ lost = 0 /\ ~Satisfied /\ lost < Losses)
=============================================================================
