--------------------------- MODULE Distribution ---------------------------
EXTENDS Rewards
VARIABLES a, b, x, y, mode, cap, issue
vars == <<a, b, x, y, mode, cap, issue>>
Init == /\ a \in 0..2 /\ b \in 0..2 /\ x \in 0..2 /\ y \in 0..2
        /\ mode \in {"separate", "together", "inactive"}
        /\ cap \in 1..2 /\ issue \in {0,1,2,9,10,11,20,23}
Next == UNCHANGED vars

\* Two owners. If only one can earn commission, the second wins ties.
First == a + x + (IF mode = "together" THEN b ELSE 0)
Second == y + (IF mode = "separate" THEN b ELSE 0)
KeepX == cap = 2 \/ First > Second
KeepY == cap = 2 \/ Second >= First
Participants == <<a, IF mode = "inactive" THEN 0 ELSE b,
                  IF KeepX THEN x ELSE 0, IF KeepY THEN y ELSE 0>>
Owners == <<IF KeepX THEN First ELSE 0, IF KeepY THEN Second ELSE 0>>

\* Independently divide using native arithmetic and award residual units
\* by scanning the entries in key order. No large amounts in this model.
RECURSIVE Biggest(_, _, _)
Biggest(weights, last, n) ==
    IF n = 1 THEN 1
    ELSE LET prior == Biggest(weights, last, n-1)
         IN IF weights[n] > weights[prior] \/ (last /\ weights[n] = weights[prior])
            THEN n ELSE prior

Divide(weights, pool, last) ==
    LET total == Total(weights)
        base == [i \in DOMAIN weights |->
                    IF total = 0 THEN 0 ELSE (pool * weights[i]) \div total]
        rest == IF total = 0 THEN 0 ELSE pool - Total(base)
        winner == Biggest(weights, last, Len(weights))
    IN [base |-> base, rest |-> rest,
        paid |-> [k \in DOMAIN base |-> base[k] + (IF k = winner THEN rest ELSE 0)]]

RewardCheck ==
    LET fee == issue \div 10
        c == Divide(Owners, fee, TRUE)
        d == Divide(Participants, issue - fee, FALSE)
        left == c.paid[1] + d.paid[3]
        right == c.paid[2] + d.paid[4]
        bonded == Participants[1] + Participants[2]
        unbonded == IF mode = "inactive" THEN b ELSE 0
        out == [live |-> TRUE, subsidy |-> 2 * issue + 4, deductions |-> 3,
                issued |-> issue, miner |-> issue + 1, cap |-> cap,
                bonds |-> <<[old |-> a, new |-> a + d.paid[1], active |-> TRUE, owner |-> 1],
                            [old |-> b, new |-> b + d.paid[2], active |-> mode # "inactive",
                             owner |-> IF mode = "together" THEN 1 ELSE 2]>>,
                banks |-> <<[old |-> x, new |-> x + left], [old |-> y, new |-> y + right]>>,
                before |-> <<bonded, unbonded, x + y>>,
                after |-> <<bonded + d.paid[1] + d.paid[2], unbonded, x + y + left + right>>,
                bondPool |-> issue - fee, finalizerPool |-> fee,
                commission |-> c, distribution |-> d]
    IN /\ RewardsPaid(out)
       /\ ~RewardsPaid([out EXCEPT !.after[1] = @ + 1])
       /\ Total(c.paid) + Total(d.paid) = IF First + Second = 0 THEN 0 ELSE issue
============================================================================
