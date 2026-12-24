---------------------------- MODULE ProposedWL4 ----------------------------
EXTENDS Wallet
CONSTANTS Recency, Fault
VARIABLES checkpoint, best, tipStamp, fin, finStamp, now, syncReady,
          completed, boundCheckpoint, verifiedFin, reportedFin,
          visible, seenFresh, seenSync, last, priorComplete
vars == <<checkpoint, best, tipStamp, fin, finStamp, now, syncReady,
          completed, boundCheckpoint, verifiedFin, reportedFin,
          visible, seenFresh, seenSync, last, priorComplete>>

\* Separate, PROPOSED P-120 comparison fixture; Wallet.tla and the draft
\* WalletReadiness.tla remain unchanged. Recency is a model parameter.
TipFresh == /\ tipStamp <= now + Recency /\ now <= tipStamp + Recency
Covered == /\ Contains(best, checkpoint)
           /\ Position(best, fin) >= Position(best, checkpoint)
InitialGate == Covered /\ syncReady /\ TipFresh
\* The draft checks fin's timestamp on EVERY report; this fixture's
\* initial gate checks the PoW BEST TIP's timestamp only at first opening.
DraftReady == ReadyToReport([best |-> best, fin |-> fin],
                            checkpoint, finStamp, now, Recency)

Init ==
    /\ checkpoint = "A" /\ best = <<"G", "A", "B">>
    /\ tipStamp = 0 /\ fin = "G" /\ finStamp = 0 /\ now = 0
    /\ syncReady = FALSE /\ completed = FALSE /\ boundCheckpoint = "-"
    /\ verifiedFin = "G" /\ reportedFin = "-"
    /\ visible = FALSE /\ seenFresh = FALSE /\ seenSync = FALSE
    /\ last = "Init" /\ priorComplete = FALSE

\* Advancing fin stands for an independently verified, durably stored
\* marker. G, A and B predate the fixture; their PoW timestamps are 0.
VerifyNextFin ==
    /\ fin # "B"
    /\ fin' = IF fin = "G" THEN "A" ELSE "B"
    /\ verifiedFin' = fin' /\ finStamp' = 0
    /\ last' = "VerifyFin" /\ reportedFin' = "-" /\ visible' = FALSE
    /\ UNCHANGED <<checkpoint, best, tipStamp, now, syncReady,
                    completed, boundCheckpoint, seenFresh, seenSync, priorComplete>>
AdvanceClock ==
    /\ now < 4 /\ now' = now + 1
    /\ last' = "Tick" /\ reportedFin' = "-" /\ visible' = FALSE
    /\ UNCHANGED <<checkpoint, best, tipStamp, fin, finStamp, syncReady,
                    completed, boundCheckpoint, verifiedFin, seenFresh, seenSync, priorComplete>>
\* Only a new block can refresh the best-tip timestamp in this fixture.
ExtendBest ==
    /\ Len(best) = 3 /\ best' = Append(best, "C") /\ tipStamp' = now
    /\ last' = "Extend" /\ reportedFin' = "-" /\ visible' = FALSE
    /\ UNCHANGED <<checkpoint, fin, finStamp, now, syncReady, completed,
                    boundCheckpoint, verifiedFin, seenFresh, seenSync, priorComplete>>
ServiceReady ==
    /\ ~syncReady /\ syncReady' = TRUE
    /\ last' = "ServiceReady" /\ reportedFin' = "-" /\ visible' = FALSE
    /\ UNCHANGED <<checkpoint, best, tipStamp, fin, finStamp, now,
                    completed, boundCheckpoint, verifiedFin, seenFresh, seenSync, priorComplete>>
ServiceUnready ==
    /\ syncReady /\ syncReady' = FALSE
    /\ last' = "ServiceUnready" /\ reportedFin' = "-" /\ visible' = FALSE
    /\ UNCHANGED <<checkpoint, best, tipStamp, fin, finStamp, now,
                    completed, boundCheckpoint, verifiedFin, seenFresh, seenSync, priorComplete>>

\* These one-condition faults expose each conjunct's independent role.
Open ==
    /\ ~completed
    /\ (InitialGate \/
        (Fault = "skip-coverage" /\ ~Covered /\ syncReady /\ TipFresh) \/
        (Fault = "skip-sync" /\ Covered /\ ~syncReady /\ TipFresh) \/
        (Fault = "skip-tip" /\ Covered /\ syncReady /\ ~TipFresh))
    /\ completed' = TRUE /\ boundCheckpoint' = checkpoint
    /\ last' = "Open" /\ reportedFin' = "-" /\ visible' = FALSE
    /\ UNCHANGED <<checkpoint, best, tipStamp, fin, finStamp, now, syncReady,
                    verifiedFin, seenFresh, seenSync, priorComplete>>
Restart ==
    /\ priorComplete' = completed
    /\ completed' = IF Fault = "forget-restart" THEN FALSE ELSE completed
    /\ last' = "Restart" /\ reportedFin' = "-" /\ visible' = FALSE
    /\ UNCHANGED <<checkpoint, best, tipStamp, fin, finStamp, now, syncReady,
                    boundCheckpoint, verifiedFin, seenFresh, seenSync>>
\* These events invalidate prior readiness, even if the checkpoint ID
\* or chain happens to be unchanged after storage replacement.
Restore ==
    /\ completed' = IF Fault = "keep-restore" THEN completed ELSE FALSE
    /\ boundCheckpoint' = IF Fault = "keep-restore" THEN boundCheckpoint ELSE "-"
    /\ last' = "Restore" /\ reportedFin' = "-" /\ visible' = FALSE
    /\ UNCHANGED <<checkpoint, best, tipStamp, fin, finStamp, now, syncReady,
                    verifiedFin, seenFresh, seenSync, priorComplete>>
CorruptionRecovery ==
    /\ completed' = IF Fault = "keep-corrupt" THEN completed ELSE FALSE
    /\ boundCheckpoint' = IF Fault = "keep-corrupt" THEN boundCheckpoint ELSE "-"
    /\ last' = "Corrupt" /\ reportedFin' = "-" /\ visible' = FALSE
    /\ UNCHANGED <<checkpoint, best, tipStamp, fin, finStamp, now, syncReady,
                    verifiedFin, seenFresh, seenSync, priorComplete>>
DeleteDatabase ==
    /\ completed' = IF Fault = "keep-delete" THEN completed ELSE FALSE
    /\ boundCheckpoint' = IF Fault = "keep-delete" THEN boundCheckpoint ELSE "-"
    /\ last' = "Delete" /\ reportedFin' = "-" /\ visible' = FALSE
    /\ UNCHANGED <<checkpoint, best, tipStamp, fin, finStamp, now, syncReady,
                    verifiedFin, seenFresh, seenSync, priorComplete>>
ChangeCheckpoint ==
    /\ checkpoint = "A" /\ checkpoint' \in {"G", "X"}
    /\ completed' = IF Fault = "keep-checkpoint" THEN completed ELSE FALSE
    /\ boundCheckpoint' = IF Fault = "keep-checkpoint" THEN boundCheckpoint ELSE "-"
    /\ last' = "Checkpoint" /\ reportedFin' = "-" /\ visible' = FALSE
    /\ UNCHANGED <<best, tipStamp, fin, finStamp, now, syncReady,
                    verifiedFin, seenFresh, seenSync, priorComplete>>

\* Explicit sync/freshness indicators are returned with both a status-only
\* observation and a verified finality report. No hidden freshening occurs.
Observe ==
    /\ seenFresh' = IF Fault = "hide-fresh" THEN TRUE ELSE TipFresh
    /\ seenSync' = IF Fault = "hide-sync" THEN TRUE ELSE syncReady
    /\ visible' = TRUE /\ reportedFin' = "-" /\ last' = "Observe"
    /\ UNCHANGED <<checkpoint, best, tipStamp, fin, finStamp, now, syncReady,
                    completed, boundCheckpoint, verifiedFin, priorComplete>>
Report ==
    /\ completed /\ boundCheckpoint = checkpoint
    /\ fin = verifiedFin /\ Contains(best, fin)
    /\ (Fault # "block-stall" \/ (syncReady /\ TipFresh))
    /\ reportedFin' = IF Fault = "forge-marker" THEN "C" ELSE fin
    /\ seenFresh' = IF Fault = "hide-fresh" THEN TRUE ELSE TipFresh
    /\ seenSync' = IF Fault = "hide-sync" THEN TRUE ELSE syncReady
    /\ visible' = TRUE
    \* An immediately preceding VerifyFin preserves both stall indicators.
    /\ last' = IF last = "VerifyFin" THEN "ReportNew" ELSE "Report"
    /\ UNCHANGED <<checkpoint, best, tipStamp, fin, finStamp, now, syncReady,
                    completed, boundCheckpoint, verifiedFin, priorComplete>>
Next == VerifyNextFin \/ AdvanceClock \/ ExtendBest \/ ServiceReady \/ ServiceUnready \/
        Open \/ Restart \/ Restore \/ CorruptionRecovery \/ DeleteDatabase \/
        ChangeCheckpoint \/ Observe \/ Report

InitialSafe == last = "Open" => InitialGate
BindingSafe == completed => boundCheckpoint = checkpoint
ResetSafe ==
    /\ (last \in {"Restore", "Corrupt", "Delete", "Checkpoint"} => ~completed)
    /\ (last = "Restart" => completed = priorComplete)
ReportSafe == reportedFin # "-" =>
    /\ completed /\ boundCheckpoint = checkpoint
    /\ reportedFin = verifiedFin /\ reportedFin = fin
    /\ Contains(best, reportedFin) /\ Covered
IndicatorSafe == visible => seenFresh = TipFresh /\ seenSync = syncReady

\* Negated reachability assertions: normal runs MUST violate each one.
NeverDraftBeforeProposed == ~(DraftReady /\ ~InitialGate /\ ~completed /\ ~syncReady)
NeverProposedOpenWithoutDraft == ~(last = "Open" /\ ~DraftReady)
NeverStalledReady == ~(completed /\ ~syncReady /\ ~TipFresh)
NeverRestartedCompletion == ~(last = "Restart" /\ completed /\ priorComplete)
NeverContinuedAgainstDraft ==
    ~(reportedFin # "-" /\ ~syncReady /\ ~TipFresh /\ ~DraftReady)
NeverNewVerifiedDuringStall ==
    ~(last = "ReportNew" /\ reportedFin = "B" /\ verifiedFin = "B" /\ ~syncReady /\ ~TipFresh)
NeverStaleIndicator == ~(visible /\ ~seenFresh)
NeverDisconnectedIndicator == ~(visible /\ ~seenSync)
=========================================================================
