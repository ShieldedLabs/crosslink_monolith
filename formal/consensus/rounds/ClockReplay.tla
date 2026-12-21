----------------------------- MODULE ClockReplay ----------------------------
EXTENDS Timing
CONSTANT Rows
VARIABLE index
Init == index = 1
Next == IF index = Len(Rows) THEN UNCHANGED index ELSE index' = index + 1
a == Rows[index]

ObservedTL0 == HeightStart(a.source, a.s)
ObservedTL1 ==
    IF a.event = "Enter" THEN RoundStart(a.before, a.s, a.params)
    ELSE Elapsed(a.step, a.delta, a.before, a.after)
ObservedTL5 ==
    IF a.event = "Arm" THEN a.timer \in 2..3 /\ TimerStart(a.s, a.timer, a.before, a.params)
    ELSE \A i \in 2..3 : TimerPresent(a.s, i)
ObservedTL6 == ExpiryPrevote(a.step, a.clocks, a.cast, a.vote)
ObservedTL9 ==
    IF a.event = "Arm" THEN a.timer = 4 /\ TimerStart(a.s, a.timer, a.before, a.params)
    ELSE TimerPresent(a.s, 4)
ObservedTL10 ==
    IF a.event = "Enter" THEN NextRound(a.s, a.target, a.proof)
    ELSE NoMissedAdvance(a.s)
=============================================================================
