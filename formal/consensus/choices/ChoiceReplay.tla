----------------------------- MODULE ChoiceReplay ---------------------------
EXTENDS Choices
CONSTANT Rows
VARIABLE index
Init == index = 1
Next == IF index = Len(Rows) THEN UNCHANGED index ELSE index' = index + 1

\* The engine reports the order it drew. The replay checks that it holds each seat once.
EverySeat(a) ==
    /\ Len(a.order) = Len(a.weights)
    /\ {a.order[i] : i \in DOMAIN a.order} = DOMAIN a.weights

ObservedTL2 ==
    LET a == Rows[index]
    IN EverySeat(a) /\ ProposalChoice(a.order, a.round, a.me, a.before.valid, a.yes, a.p)

ObservedTL3 ==
    LET a == Rows[index]
    IN FreshPrevote(a.p, a.before.lock, a.yes, a.expired, a.vote)

ObservedTL4 ==
    LET a == Rows[index]
    IN ReproposalPrevote(a.weights, a.p, a.proof, a.before.lock, a.yes, a.expired, a.vote)

ObservedTL7 ==
    LET a == Rows[index]
    IN AdoptValue(a.weights, a.step, a.p, a.me # 0, a.yes, a.counted, a.cert, a.before, a.after)

ObservedTL8 ==
    LET a == Rows[index]
    IN NilPrecommit(a.weights, a.step, a.round, a.counted, a.expired, a.before, a.after)

ObservedTL12 ==
    LET a == Rows[index]
    IN EverySeat(a) /\ Decision(a.order, a.weights, a.p, a.cert)
=============================================================================
