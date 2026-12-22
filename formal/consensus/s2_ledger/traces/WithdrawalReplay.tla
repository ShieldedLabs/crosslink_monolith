-------------------------- MODULE WithdrawalReplay --------------------------
EXTENDS Staking
CONSTANT Rows
VARIABLE i
Init == i = 1
Next == IF i = Len(Rows) THEN UNCHANGED i ELSE i' = i + 1

\* These scenarios hold all non-finality preconditions true.
ObservedWithdrawal ==
    LET r == Rows[i]
    IN /\ r.read
       /\ r.candidate = ParentFinality(r.parent, r.cited, r.sigma)
       /\ r.accepted = WithdrawalAllowed(r.parent, r.cited, r.sigma, r.unbonded)
==============================================================================
