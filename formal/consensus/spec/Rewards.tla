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

RECURSIVE Total(_)
Total(values) ==
    IF Len(values) = 0 THEN Zero ELSE Plus(Head(values), Total(Tail(values)))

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

\* ## D1–D3, CM1. All entries in both lists are in ascending raw key order.
\* An owner is an index into the banks, including finalizers with zero balance.
\* Both rosters and both pools use the state before any credit in this block.
Stakes(bonds, banks) ==
    [f \in DOMAIN banks |->
        Plus(banks[f].old, Total([k \in DOMAIN bonds |->
            IF bonds[k].active /\ bonds[k].owner = f THEN bonds[k].old ELSE Zero]))]

RosterWeights(stakes, cap) ==
    [f \in DOMAIN stakes |->
        LET ahead == {g \in DOMAIN stakes : Less(stakes[f], stakes[g])
                          \/ (stakes[f] = stakes[g] /\ g > f)}
        IN IF Cardinality(ahead) < cap THEN stakes[f] ELSE Zero]

BondWeights(bonds, banks, roster) ==
    [k \in DOMAIN bonds |-> IF bonds[k].active THEN bonds[k].old ELSE Zero] \o
    [f \in DOMAIN banks |-> IF roster[f] = Zero THEN Zero ELSE banks[f].old]

\* ## D4–D6, CM2–CM3. First allocate the whole-number shares. For an empty
\* pool of recipients, issue nothing. Otherwise give the entire remainder
\* to the largest weight. Ties go to the first bond, then the first bank
\* (smallest key), but to the largest finalizer key for commission.
Allocation(pool, weights, highKey, shares) ==
    LET total == Total(weights)
        wins(i) == \A j \in DOMAIN weights :
            Less(weights[j], weights[i]) \/
            (weights[j] = weights[i] /\ IF highKey THEN j <= i ELSE j >= i)
    IN /\ DOMAIN shares.base = DOMAIN weights
       /\ DOMAIN shares.paid = DOMAIN weights
       /\ IF total = Zero
          THEN /\ shares.rest = Zero
               /\ \A i \in DOMAIN weights : shares.base[i] = Zero
          ELSE /\ Plus(Total(shares.base), shares.rest) = pool
               /\ \A i \in DOMAIN weights : FloorRatio(shares.base[i], weights[i], pool, total)
       /\ \A i \in DOMAIN weights :
            shares.paid[i] = Plus(shares.base[i], IF wins(i) THEN shares.rest ELSE Zero)

\* ## Accounting. With a positive roster cap, a positive stake supplies
\* participants for both pools. In its absence the whole share is unissued.
Conservation(r) ==
    LET present == \/ \E k \in DOMAIN r.bonds : r.bonds[k].active /\ r.bonds[k].old # Zero
                   \/ \E f \in DOMAIN r.banks : r.banks[f].old # Zero
        credited == IF present THEN r.issued ELSE Zero
        agrees(entries, i) ==
            Plus(r.before[i], Total([j \in DOMAIN entries |-> entries[j].new])) =
            Plus(r.after[i], Total([j \in DOMAIN entries |-> entries[j].old]))
    IN /\ r.cap > 0
       /\ r.after[2] = r.before[2]
       /\ Total(r.after) = Plus(Total(r.before), credited)
       /\ agrees(r.bonds, 1) /\ agrees(r.banks, 3)

\* ## O3–O4, I4. Apply both allocations together. An ineligible bond keeps
\* its old value. Unissued balances do not enter the ledger or either pool.
RewardsPaid(r) ==
    LET roster == RosterWeights(Stakes(r.bonds, r.banks), r.cap)
        positions == BondWeights(r.bonds, r.banks, roster)
        bond == [k \in DOMAIN r.bonds |-> r.distribution.paid[k]]
        bank == [f \in DOMAIN r.banks |->
                    Plus(r.distribution.paid[Len(bond) + f], r.commission.paid[f])]
    IN /\ Issuance(r) /\ Conservation(r)
       /\ FloorRatio(r.finalizerPool, r.issued, One, Ten)
       /\ Plus(r.bondPool, r.finalizerPool) = r.issued
       /\ Allocation(r.bondPool, positions, FALSE, r.distribution)
       /\ Allocation(r.finalizerPool, roster, TRUE, r.commission)
       /\ \A k \in DOMAIN bond : r.bonds[k].new = Plus(r.bonds[k].old, bond[k])
       /\ \A f \in DOMAIN bank : r.banks[f].new = Plus(r.banks[f].old, bank[f])
       /\ r.after = <<Plus(r.before[1], Total(bond)), r.before[2], Plus(r.before[3], Total(bank))>>
=============================================================================
