------------------------- MODULE InterruptedImport -------------------------
EXTENDS RecoveryProgress
CONSTANT BypassDivergence
ASSUME /\ Target = 2 /\ LiveEnd = 2 /\ ExactBound = {1, 2}
       /\ BypassDivergence \in BOOLEAN

\* A proper checked prefix has been imported, while the exact next body and
\* certificate are present but not yet verified. Interrupt drops only that
\* pending successor; it must not erase the previously checked prefix.
PrefixPending == /\ mode = "active" /\ ~interrupted /\ verified = 1
                 /\ body[1] = "valid" /\ cert[1] = "exact"
                 /\ body[2] = "valid" /\ cert[2] = "exact"
InterruptedPrefix == /\ interrupted /\ mode = "stopped" /\ verified = 1
                     /\ body[1] = "valid" /\ cert[1] = "exact"
                     /\ body[2] = "missing" /\ cert[2] = "missing"
ScenarioInterrupt == Interrupt /\ PrefixPending

\* Test-only counterfactual: accept a divergent import as active AFTER it has
\* been marked divergent. The normal receiving, verifying and voting steps
\* can then run, without changing the honest actions or bypassing evidence.
UnsafeResume == /\ BypassDivergence /\ mode = "diverged"
                /\ mode' = "active"
                /\ UNCHANGED <<body, cert, verified, interrupted, liveOn,
                                historyOn, historicalChecked, privateRestored,
                                syncFlag, voted, unsafeVote, badBodyUsed, badCertUsed>>
\* Disallow verifying the pending second slot before interruption. Otherwise
\* retain the original Next and fairness, except that an interruption must
\* follow the checked-prefix/pending-successor scenario above.
ScenarioNext == \/ (Next /\ (~Interrupt \/ PrefixPending)
                         /\ (~Verify \/ verified # 1 \/ interrupted))
                \/ UnsafeResume
ScenarioSpec == Init /\ [][ScenarioNext]_state /\ FairRecovery
                /\ WF_state(ScenarioInterrupt)

\* Temporal suffix property: once marked divergent, every subsequent state
\* retains the same proper prefix and cannot vote. Unlike ~Ready, this checks
\* actual state transitions including later recover/verify/vote actions.
DivergenceFreezesProgress == [] (mode = "diverged" =>
                                 [] (mode = "diverged" /\ verified = 1 /\ ~voted))
DivergenceNoFurtherVerify == [] (mode = "diverged" => [] (verified = 1))
DivergenceNoVote == [] (mode = "diverged" => [] (~voted))
EventuallyInterruptedPrefix == <> InterruptedPrefix
NeverInterruptedPrefix == ~InterruptedPrefix
NeverDivergedPrefix == ~(mode = "diverged" /\ verified = 1 /\
                         body[1] = "valid" /\ cert[1] = "exact" /\
                         body[2] = "missing" /\ cert[2] = "missing" /\ ~voted)
NeverMatchingVote == ~(interrupted /\ voted /\ mode = "active" /\
                      verified = Target /\ privateRestored)
=============================================================================
