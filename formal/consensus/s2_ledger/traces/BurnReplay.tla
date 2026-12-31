---------------------------- MODULE BurnReplay ----------------------------
EXTENDS Slashing
CONSTANT Rows
VARIABLE i
Init == i = 1
Next == IF i = Len(Rows) THEN UNCHANGED i ELSE i' = i + 1

ObservedBurn ==
    LET r == Rows[i]
    IN /\ \A k \in DOMAIN r.bonds :
              LET b == r.bonds[k]
              IN BurnStatus(r.calendar, r.height, b.history, b.before, b.after)
       /\ \A k \in DOMAIN r.banks :
              LET f == r.banks[k]
              IN FinalizerRewardsBurn(f.targeted, f.before, f.after)
       /\ BurnAccounting(r.before, r.after)
============================================================================
