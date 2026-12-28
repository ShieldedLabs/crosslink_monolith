--------------------- MODULE ValidationOrderReplay ---------------------
EXTENDS ValidationOrder
CONSTANT Rows
VARIABLE cursor

ReplayInit == cursor = 1 /\ state = Rows[1]
ReplayNext ==
    IF cursor = Len(Rows)
    THEN UNCHANGED <<cursor, state>>
    ELSE /\ cursor' = cursor + 1
         /\ state' = Rows[cursor + 1]
(* TF2 for a nonempty scheduled set. Inputs are the heights carried by the
   candidate. Membership also rules out a bound strictly above every height. *)
GreatestScheduled(bound, heights) ==
    /\ \E i \in DOMAIN heights : bound = heights[i]
    /\ \A i \in DOMAIN heights : heights[i] <= bound

(* The host-boundary fixture supplies the decided parent's actual bound.
   Its remaining contextual checks have their passing fixture values. *)
ContextualPremise(row) ==
    IF "parentBound" \in DOMAIN row THEN row.bound >= row.parentBound
    ELSE row.contextual

ObservedOrder ==
    /\ state.verdict = OrderVerdict(state.intrinsic, state.parentKnown,
                                   state.known, ContextualPremise(state))
    /\ IF "activations" \in DOMAIN state
       THEN state.intrinsic = GreatestScheduled(state.bound, state.activations)
       ELSE TRUE
========================================================================
