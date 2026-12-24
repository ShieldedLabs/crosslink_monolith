------------------------- MODULE WalletReadiness -------------------------
EXTENDS Wallet
CONSTANTS Recency, Fault
VARIABLES checkpoint, fin, stamp, now, ready, verifiedAt, reported,
          nodeFinal, certChecked, independentlyCertified, last, priorReady
vars == <<checkpoint, fin, stamp, now, ready, verifiedAt, reported,
          nodeFinal, certChecked, independentlyCertified, last, priorReady>>

\* Illustrative finite chain, NOT a choice of the disclosure threshold.
Best == <<"G", "A", "B">>
Fresh == /\ stamp <= now + Recency /\ now <= stamp + Recency
CaughtUp == Position(Best, fin) >= Position(Best, checkpoint)
Gate ==
    /\ ready /\ verifiedAt = checkpoint
    /\ ReadyToReport([best |-> Best, fin |-> fin], checkpoint, stamp, now, Recency)
\* The observation is available even when initial finality disclosure is gated.
\* It separates the persisted gate, live freshness, catch-up and WL3 evidence.
WalletObservation ==
    [readiness |-> ready, freshness |-> Fresh, caughtUp |-> CaughtUp,
     nodeReportedFinal |-> nodeFinal,
     independentlyCertified |-> independentlyCertified]

Init ==
    /\ checkpoint = "G" /\ fin = "G" /\ stamp = 1 /\ now = 1
    /\ ready = FALSE /\ verifiedAt = "-" /\ reported = FALSE
    /\ nodeFinal = FALSE /\ certChecked = FALSE
    /\ independentlyCertified = FALSE
    /\ last = "Init" /\ priorReady = FALSE

\* A completed checkpoint verification establishes the durable readiness
\* binding. The validity and provenance of that verification are assumptions.
Verify ==
    /\ ~ready /\ CaughtUp
    /\ ready' = TRUE /\ verifiedAt' = checkpoint
    /\ last' = "Verify" /\ reported' = FALSE
    /\ UNCHANGED <<checkpoint, fin, stamp, now, nodeFinal,
                    certChecked, independentlyCertified, priorReady>>

\* A normal process restart keeps durable readiness, but recomputes freshness.
Restart ==
    /\ last' = "Restart" /\ priorReady' = ready
    /\ ready' = IF Fault = "restart" THEN FALSE ELSE ready
    /\ reported' = FALSE
    /\ UNCHANGED <<checkpoint, fin, stamp, now, verifiedAt, nodeFinal,
                    certChecked, independentlyCertified>>

\* Restored storage, a changed release checkpoint, and deleted state all
\* require a new verification; no recovered boolean alone establishes trust.
Restore ==
    /\ last' = "Restore" /\ priorReady' = ready
    /\ ready' = IF Fault = "restore" THEN ready ELSE FALSE
    /\ verifiedAt' = IF Fault = "restore" THEN verifiedAt ELSE "-"
    /\ reported' = FALSE
    /\ UNCHANGED <<checkpoint, fin, stamp, now, nodeFinal,
                    certChecked, independentlyCertified>>
ChangeCheckpoint ==
    /\ checkpoint = "G" /\ checkpoint' = "A"
    /\ last' = "CheckpointChange" /\ priorReady' = ready
    /\ ready' = IF Fault = "checkpoint" THEN ready ELSE FALSE
    /\ verifiedAt' = IF Fault = "checkpoint" THEN verifiedAt ELSE "-"
    /\ reported' = FALSE
    /\ UNCHANGED <<fin, stamp, now, nodeFinal, certChecked,
                    independentlyCertified>>
DeleteState ==
    /\ last' = "Delete" /\ priorReady' = ready
    /\ ready' = IF Fault = "delete" THEN ready ELSE FALSE
    /\ verifiedAt' = IF Fault = "delete" THEN verifiedAt ELSE "-"
    /\ reported' = FALSE
    /\ UNCHANGED <<checkpoint, fin, stamp, now, nodeFinal,
                    certChecked, independentlyCertified>>

Tick ==
    /\ now < 4 /\ now' = now + 1 /\ last' = "Tick" /\ reported' = FALSE
    /\ UNCHANGED <<checkpoint, fin, stamp, ready, verifiedAt, nodeFinal,
                    certChecked, independentlyCertified, priorReady>>
AdvanceFin ==
    /\ fin # "B"
    /\ fin' = IF fin = "G" THEN "A" ELSE "B"
    /\ stamp' = now /\ last' = "Advance" /\ reported' = FALSE
    /\ UNCHANGED <<checkpoint, now, ready, verifiedAt, nodeFinal,
                    certChecked, independentlyCertified, priorReady>>
\* Query B has one confirmation even initially, but is not yet final.
ObserveNodeFinal ==
    /\ fin = "B" /\ nodeFinal' = TRUE
    /\ last' = "NodeFinal" /\ reported' = FALSE
    /\ UNCHANGED <<checkpoint, fin, stamp, now, ready, verifiedAt,
                    certChecked, independentlyCertified, priorReady>>
CheckCertificate ==
    /\ certChecked' = TRUE /\ independentlyCertified' = TRUE
    /\ last' = "Certificate" /\ reported' = FALSE
    /\ UNCHANGED <<checkpoint, fin, stamp, now, ready, verifiedAt,
                    nodeFinal, priorReady>>
FaultCertificate ==
    /\ Fault = "certificate" /\ ~certChecked
    /\ independentlyCertified' = TRUE
    /\ last' = "Certificate" /\ reported' = FALSE
    /\ UNCHANGED <<checkpoint, fin, stamp, now, ready, verifiedAt,
                    nodeFinal, certChecked, priorReady>>
Report ==
    /\ Gate \/ (Fault = "stale" /\ ready /\ ~Fresh)
    /\ reported' = TRUE /\ last' = "Report"
    /\ UNCHANGED <<checkpoint, fin, stamp, now, ready, verifiedAt,
                    nodeFinal, certChecked, independentlyCertified, priorReady>>
Next == Verify \/ Restart \/ Restore \/ ChangeCheckpoint \/ DeleteState \/
        Tick \/ AdvanceFin \/ ObserveNodeFinal \/ CheckCertificate \/
        FaultCertificate \/ Report

DisclosureSafe == reported => Gate
ObservationSafe ==
    /\ WalletObservation.freshness = Fresh
    /\ WalletObservation.caughtUp = CaughtUp
    /\ WalletObservation.readiness = ready
    /\ (Gate => WalletObservation.freshness /\ WalletObservation.caughtUp)
ResetSafe ==
    /\ (last \in {"Restore", "CheckpointChange", "Delete"} => ~ready)
    /\ (last = "Restart" => ready = priorReady)
BindingSafe == ready => verifiedAt = checkpoint
NodeClaimSafe == nodeFinal => fin = "B"
IndependentClaimSafe == independentlyCertified => certChecked
\* Expected-reachable negative controls: a stall makes the old stamp stale;
\* changing the checkpoint before fin catches up leaves the gate closed.
AlwaysFresh == WalletObservation.freshness
AlwaysCaughtUp == WalletObservation.caughtUp
\* Explicitly no implication from confirmations or node report to certification.
\* Only the independent certificate-check action can establish certChecked.
=========================================================================
