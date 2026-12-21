----------------------------- MODULE ActionsReplay -----------------------------
EXTENDS Staking
CONSTANT Rows
VARIABLE i
Init == i = 1
Next == IF i = Len(Rows) THEN UNCHANGED i ELSE i' = i + 1

ObservedActions ==
    LET r == Rows[i]
        clear == IF r.action.kind = "Withdraw" /\ r.bond.state = "Unbonding"
                 THEN WithdrawalAllowed(r.path, r.cited, r.sigma, r.bond.unbonded)
                 ELSE FALSE
    IN r.accepted = ValidAction(r.rules, r.height, r.bond, r.bank, r.terminated, r.action, clear)
================================================================================
