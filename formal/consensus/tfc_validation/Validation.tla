---------------------------- MODULE Validation ----------------------------
EXTENDS Naturals, Sequences

(* Typed Tail Confirmation at one snapshot. Parent certificate, namespace,
   version and schedule checks have already succeeded in this scope. *)
Verdict(intrinsic, known, contextual) ==
    IF ~intrinsic THEN "Reject"
    ELSE IF ~known THEN "Defer"
    ELSE IF contextual THEN "Accept" ELSE "Reject"

Allowed(a) ==
    /\ a.verdict = Verdict(a.intrinsic, a.known, a.contextual)
    /\ a.request = (a.intrinsic /\ ~a.known)

VARIABLE state
Init ==
    \E intrinsic, known, contextual \in BOOLEAN :
        state = [intrinsic |-> intrinsic, known |-> known,
                 contextual |-> contextual,
                 verdict |-> Verdict(intrinsic, known, contextual),
                 request |-> intrinsic /\ ~known]
Next == UNCHANGED state
IntrinsicRefusal == ~state.intrinsic => state.verdict = "Reject" /\ ~state.request
ContextDeferral == state.intrinsic /\ ~state.known => state.verdict = "Defer" /\ state.request
ContextResolution == state.intrinsic /\ state.known =>
    state.verdict = (IF state.contextual THEN "Accept" ELSE "Reject") /\ ~state.request
=============================================================================
