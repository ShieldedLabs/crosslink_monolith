-------------------------- MODULE LaterRecovery --------------------------
EXTENDS RecoveryProgress
VARIABLE lateVerified
lateState == <<state, lateVerified>>

\* An independent receiver starts at zero only AFTER live service has ended.
\* Each step consumes a historically checked body plus required evidence;
\* this is an availability abstraction, not a model of byte transfer or proof
\* verification by the second receiver. No live source can help this receiver.
LateInit == Init /\ lateVerified = 0
LateReceive == /\ ~liveOn /\ historyOn /\ FixedService
               /\ lateVerified < LiveEnd
               /\ (lateVerified + 1) \in historicalChecked
               /\ lateVerified' = lateVerified + 1
               /\ UNCHANGED state
LateNext == (Next /\ UNCHANGED lateVerified) \/ LateReceive
LateSpec == LateInit /\ [][LateNext]_lateState
            /\ FairRecovery /\ WF_lateState(LateReceive)
LateTypeOK == lateVerified \in 0..LiveEnd
EventuallyLateRecovered == <> (lateVerified = LiveEnd)
=============================================================================
