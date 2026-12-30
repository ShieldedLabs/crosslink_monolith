--------------------------- MODULE Distribution ---------------------------
EXTENDS Rewards
VARIABLES wa, wb, wx, y, u, issue
vars == <<wa, wb, wx, y, u, issue>>

\* A share pool at small scale, worked independently of Rewards with exact
\* rational worths in quarters of a zatoshi: two active bonds worth wa and wb,
\* a roster bank worth wx, an idle bank of y zatoshis, which earns nothing,
\* and an unbonding bond of fixed value u. One seat, held by the roster bank.
Init == /\ wa \in 0..9 /\ wb \in 0..9 /\ wx \in 0..5 /\ y \in 0..1 /\ u \in 0..1
        /\ issue \in {0, 1, 9, 10, 11, 23}
Next == UNCHANGED vars

Q == 4
Fee == issue \div 10
P == issue - Fee
T == wa + wb + wx

\* The bond pool raises every worth by (T + P) / T; the commission is minted
\* into the roster bank at that price. With no holder nothing is paid.
Grown(w) == IF T = 0 THEN w \div Q ELSE (w * (T + Q * P)) \div (Q * T)
BankNew == IF T = 0 THEN wx \div Q ELSE (wx * (T + Q * P) + Q * Fee * T) \div (Q * T)

\* The pools after the actions are the previous block's, read off the pool.
Delegated(w1, w2, scale, denominator) == ((w1 + w2) * scale) \div denominator
Before == <<Delegated(wa, wb, 1, Q), u, (T + Q * y) \div Q - Delegated(wa, wb, 1, Q)>>
After ==
    IF T = 0 THEN Before
    ELSE LET delegated == Delegated(wa, wb, T + Q * P, Q * T)
         IN <<delegated, u, (T + Q * (P + Fee) + Q * y) \div Q - delegated>>

Row(bonds, banks, after) ==
    [live |-> TRUE, subsidy |-> 2 * issue + 4, deductions |-> 3, issued |-> issue,
     miner |-> issue + 1, cap |-> 1, bondPool |-> P, finalizerPool |-> Fee,
     bonds |-> bonds, banks |-> banks, before |-> Before, after |-> after]

Bonds == <<[active |-> TRUE, old |-> wa \div Q, new |-> Grown(wa)],
           [active |-> TRUE, old |-> wb \div Q, new |-> Grown(wb)],
           [active |-> FALSE, old |-> u, new |-> u]>>
Banks == <<[old |-> wx \div Q, new |-> BankNew], [old |-> y, new |-> y]>>

\* Correct outcomes pass. While some holder is paid the pools gain exactly
\* the issuance, and a minted zatoshi fails; with nobody to pay, the pools
\* keep what they held and the issuance goes to the NSM. A bond whose reward
\* went to the other bond fails whenever that reward was two zatoshis or more
\* and the bond read at least one: a bond that reads 0 may hold nothing.
RewardCheck ==
    LET right == Row(Bonds, Banks, After)
        minted == Row(Bonds, Banks, [After EXCEPT ![1] = @ + 1])
        gain == Grown(wa) - wa \div Q
        moved == Row([Bonds EXCEPT ![1].new = wa \div Q, ![2].new = @ + gain], Banks, After)
    IN /\ RewardsPaid(right)
       /\ T > 0 => ~RewardsPaid(minted) /\ Total(After) = Total(Before) + issue
       /\ T = 0 => After = Before
       /\ (gain >= 2 /\ wa >= Q) => ~RewardsPaid(moved)
============================================================================
