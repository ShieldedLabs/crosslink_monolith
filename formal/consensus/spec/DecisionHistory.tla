----------------------- MODULE DecisionHistory -----------------------
EXTENDS Naturals, Sequences

\* ## SYNC-S001. Recover the same decisions before voting
\*
\* 'live' is the complete, ordered prefix already committed before the
\* restart. 'restored' is the prefix reconstructed so far. Compare seats
\* in order, including their voting weights. A stopped B4 node may retain
\* a historical TFC whose snapshot state is no longer available.
SamePrefix(live, restored, stopped) ==
    /\ Len(restored) <= Len(live)
    /\ \A i \in 1..Len(restored) :
        /\ restored[i].tfc = live[i].tfc
        /\ restored[i].snapshot = live[i].snapshot
        /\ ~stopped => restored[i].roster = live[i].roster

\* A partial prefix cannot authorize voting at the missing height.
\* Reaching the tip does not override a B4 stop or any other hold.
RecoverySafe(live, restored, stopped, suspended, task, output) ==
    /\ SamePrefix(live, restored, stopped)
    /\ Len(restored) < Len(live) => stopped \/ suspended
    /\ stopped \/ suspended => ~task /\ ~output
=====================================================================
