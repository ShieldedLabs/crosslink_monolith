----------------------------- MODULE Admission -----------------------------
EXTENDS Naturals

\* P-091 assumption study: a bounded control queue has one effective slot.
\* A busy source offers first, then a reachable honest source offers one
\* continuously useful status, then the scheduler serves the admitted record.
\* Every processing stage is weakly fair. ReserveHonest represents an admission
\* opportunity for the honest source, not behavior proved of the Rust node.
\* The STP receive ring precedes both Rust inboxes. Its default 4096 slots can
\* drop the honest packet before the transport/runtime priority rules run.
\* ReserveHonest is the strong premise that every modeled honest offer passes
\* the STP ring and both Rust inboxes. A weaker, eventually recurring ring
\* opportunity is not established by this model or the current Rust checks.
CONSTANT ReserveHonest
ASSUME ReserveHonest \in BOOLEAN
VARIABLES phase, queued, served, beat
vars == <<phase, queued, served, beat>>

Init ==
    /\ phase = "Fill"
    /\ queued = "Empty"
    /\ served = FALSE
    /\ beat = FALSE

Fill ==
    /\ phase = "Fill"
    /\ queued' = "Busy"
    /\ phase' = "Offer"
    /\ UNCHANGED <<served, beat>>

Offer ==
    /\ phase = "Offer"
    /\ queued' = IF ReserveHonest THEN "Honest" ELSE queued
    /\ phase' = "Serve"
    /\ UNCHANGED <<served, beat>>

Serve ==
    /\ phase = "Serve"
    /\ served' = (served \/ (queued = "Honest"))
    /\ queued' = "Empty"
    /\ phase' = "Fill"
    /\ beat' = ~beat

Next == Fill \/ Offer \/ Serve
TypeOK ==
    /\ phase \in {"Fill", "Offer", "Serve"}
    /\ queued \in {"Empty", "Busy", "Honest"}
    /\ served \in BOOLEAN
    /\ beat \in BOOLEAN

Spec ==
    /\ Init
    /\ [][Next]_vars
    /\ WF_vars(Fill)
    /\ WF_vars(Offer)
    /\ WF_vars(Serve)

\* Fair service alone cannot imply this when admission always drops Honest.
HonestEventuallyServed == <>served
=============================================================================
