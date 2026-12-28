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
ObservedOrder ==
    state.verdict = OrderVerdict(state.intrinsic, state.parentKnown,
                                state.known, state.contextual)
========================================================================
