-------------------------- MODULE WithdrawalReplay --------------------------
EXTENDS Staking
CONSTANT Rows
VARIABLE i
Init == i = 1
Next == IF i = Len(Rows) THEN UNCHANGED i ELSE i' = i + 1

\* These scenarios hold all non-finality preconditions true. Before
\* FeaturenetUpgrade4 the validator does not consult a finality floor.
ObservedWithdrawal ==
    LET r == Rows[i]
    IN IF ~r.active THEN ~r.read /\ r.accepted
       ELSE /\ r.read
            /\ r.candidate = ParentFinality(r.parent, r.cited, r.sigma)
            /\ r.accepted = WithdrawalAllowed(r.parent, r.cited, r.sigma, r.unbonded)
==============================================================================
