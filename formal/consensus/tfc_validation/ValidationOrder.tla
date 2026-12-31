------------------------- MODULE ValidationOrder -------------------------
EXTENDS Validation

(* Parent availability is a supplied status. This model neither constructs nor
   verifies a certificate. Other validity inputs are fixed in the P-121 scope. *)
OrderVerdict(intrinsic, parentKnown, snapshotKnown, contextual) ==
    IF ~intrinsic THEN "Reject"
    ELSE IF ~parentKnown THEN "Defer"
    ELSE Verdict(intrinsic, snapshotKnown, contextual)

OrderInit ==
    \E intrinsic, parentKnown, known, contextual \in BOOLEAN :
        state = [intrinsic |-> intrinsic, parentKnown |-> parentKnown,
                 known |-> known, contextual |-> contextual,
                 verdict |-> OrderVerdict(intrinsic, parentKnown, known, contextual)]
IntrinsicFinal == ~state.intrinsic => state.verdict = "Reject"
MissingParentDefers == state.intrinsic /\ ~state.parentKnown => state.verdict = "Defer"
KnownParentReduction == state.parentKnown =>
    state.verdict = Verdict(state.intrinsic, state.known, state.contextual)
=============================================================================
