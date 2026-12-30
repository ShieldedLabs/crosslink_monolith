------------------------------ MODULE Rewards ------------------------------
EXTENDS Naturals, Sequences, FiniteSets

\* # S2.2. Every PoW block pays from its own post-action state
\*
\* Amounts are natural numbers of zatoshis. Only these operations are
\* replaced in large node replays, where a product may need 128 bits.
Zero == 0
One == 1
Ten == 10
Plus(a, b) == a + b
Times(a, b) == a * b
Less(a, b) == a < b

AtMost(a, b) == ~Less(b, a)

RECURSIVE Total(_)
Total(values) ==
    IF Len(values) = 0 THEN Zero ELSE Plus(Head(values), Total(Tail(values)))

RECURSIVE Count(_)
Count(n) == IF n = 0 THEN Zero ELSE Plus(Count(n - 1), One)

\* ## I1, I3. After Zcash deductions the miner gets the odd zatoshi.
\* Nothing about votes, citations, the selected chain or fin enters the split.
Issuance(r) ==
    /\ r.subsidy = Plus(r.deductions, Plus(r.miner, r.issued))
    /\ IF r.live THEN r.miner \in {r.issued, Plus(r.issued, One)}
       ELSE r.issued = Zero

\* q is exactly floor(numerator / denominator) for a positive denominator.
\* The two bounds also check the rounding direction.
FloorRatio(q, weight, pool, denominator) ==
    LET numerator == Times(weight, pool)
    IN /\ ~Less(numerator, Times(q, denominator))
       /\ Less(numerator, Times(Plus(q, One), denominator))

\* ## The share pool (P1 to P4), as far as observed values show it.
\*
\* Each active bond and each bank in the rewards roster holds shares of one
\* pool; a value is its shares' worth rounded down. The fractions are not
\* observed, so these are the bounds any holder's worth w obeys: the observed
\* value v has v <= w < v + 1, and the pool's total T, the sum of its
\* holders' worths, lies between the sum of the active bonds' values and the
\* sum of every value plus one per holder. A block's bond pool P raises every
\* worth by the factor (T + P) / T; commission is minted into the roster
\* banks at that price and changes no other worth, beyond the unminted dust,
\* under one zatoshi, that stays with every holder.
Values(entries, pick(_)) ==
    [i \in DOMAIN entries |-> IF pick(entries[i]) THEN entries[i].new ELSE Zero]

ActiveIn(r) == {k \in DOMAIN r.bonds : r.bonds[k].active}

\* ## Accounting. The pools after the payout are read off the share pool:
\* delegated is the active bonds' worth together, rounded down once, so it
\* covers their values and exceeds them by under one zatoshi per bond;
\* undelegated is the unbonding bonds' fixed values; finalizer rewards is the
\* rest of what the pool and the idle banks hold, rounded down. What entered
\* and is not held goes to the NSM, so the pools never hold more than the
\* pools after the block's actions plus the issuance: no block mints.
Pools(r) ==
    LET active == Total(Values(r.bonds, LAMBDA b : b.active))
        unbonding == Total(Values(r.bonds, LAMBDA b : ~b.active))
        banks == Total([f \in DOMAIN r.banks |-> r.banks[f].new])
        holders == Count(Cardinality(ActiveIn(r)) + Len(r.banks))
    IN /\ r.after[2] = unbonding
       /\ AtMost(active, r.after[1])
       /\ AtMost(r.after[1], Plus(active, Count(Cardinality(ActiveIn(r)))))
       /\ AtMost(banks, r.after[3])
       /\ AtMost(Plus(r.after[1], r.after[3]), Plus(Plus(active, banks), holders))
       /\ AtMost(Total(r.after), Plus(Total(r.before), r.issued))

\* ## O3. A payout takes from nobody: an active bond's or a bank's value
\* never falls, and an unbonding bond keeps its fixed value. Only banks in
\* the rewards roster earn, so at most cap banks gain.
NoLoss(r) ==
    /\ \A k \in DOMAIN r.bonds :
          IF r.bonds[k].active THEN AtMost(r.bonds[k].old, r.bonds[k].new)
          ELSE r.bonds[k].new = r.bonds[k].old
    /\ \A f \in DOMAIN r.banks : AtMost(r.banks[f].old, r.banks[f].new)
    /\ Cardinality({f \in DOMAIN r.banks : Less(r.banks[f].old, r.banks[f].new)}) <= r.cap

\* ## O3, P2. Every active bond earns its worth's share of the bond pool.
\* With gain g = new - old and rate P / T, g > old * P / T - 1 and
\* g < (old + 1) * (P + 1) / T + 1. Bounding T below by the active bonds'
\* values S and above by every value plus one per holder, N, and moving
\* the old values across so no subtraction is needed:
\*   new * S < old * S + (old + 1) * (P + 1) + S
\*   old * P + old * N < (new + 1) * N
\* The bond pool is paid only when some bond is active.
Proportional(r) ==
    LET S == Total([k \in DOMAIN r.bonds |-> IF r.bonds[k].active THEN r.bonds[k].old ELSE Zero])
        N == Plus(Plus(S, Total([f \in DOMAIN r.banks |-> r.banks[f].old])),
                  Count(Cardinality(ActiveIn(r)) + Len(r.banks)))
        P == r.bondPool
        wide(x) == Times(x, One)
    IN \A k \in ActiveIn(r) :
          LET old == r.bonds[k].old
              new == r.bonds[k].new
          IN /\ Less(Times(new, S),
                     Plus(Plus(Times(old, S), Times(Plus(old, One), Plus(P, One))), wide(S)))
             /\ Less(Plus(Times(old, P), Times(old, N)), Times(Plus(new, One), N))

\* ## O4, I4, CM1. A tenth of the issuance, rounded down, is commission and
\* the rest the bond pool. All of it is paid while some bond or roster bank
\* holds shares; what is not is counted by Pools as the NSM's.
RewardsPaid(r) ==
    /\ Issuance(r)
    /\ r.cap > 0
    /\ FloorRatio(r.finalizerPool, r.issued, One, Ten)
    /\ Plus(r.bondPool, r.finalizerPool) = r.issued
    /\ Pools(r)
    /\ NoLoss(r)
    /\ Proportional(r)
=============================================================================
