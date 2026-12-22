------------------------------ MODULE Staking ------------------------------
EXTENDS Finality

\* # S2. Consensus uses the chain the block extends
\*
\* ## Withdrawal finality (S2.4, WD5)
\*
\* parent runs from genesis to the parent of the withdrawal block.
\* cited is the snapshot named by that parent's fat pointer, or "-" if
\* it cites nothing. Candidate returns a position. Heights start at zero.
\* The child's citation, the node's best tip and its fin are not inputs.
ParentFinality(parent, cited, sigma) ==
    IF cited = "-" THEN <<>> ELSE <<Candidate(parent, cited, sigma) - 1>>

\* This is one gate. Passing it alone does not make a withdrawal valid.
\* Even if the parent finalizes the unbond itself, the bond must wait.
WithdrawalAllowed(parent, cited, sigma, unbonded) ==
    LET height == ParentFinality(parent, cited, sigma)
    IN IF height = <<>> THEN FALSE ELSE height[1] > unbonded

\* ## S2.3. Contextual admission of one staking action
\*
\* Use the bond and lockbox after burns and all earlier transactions of
\* this block, before any rewards. Assume a well-formed, authorized action
\* with valid addresses, value balance and amount bounds. Calendar and
\* upgrade heights are chain parameters. The replay also covers old rules.
\* Amounts need only preserve order, equality, zero and membership in the
\* powers of ten. A burn affects the available balance once. Commission
\* credited at the end of that block can fund a later conversion.
StakingDay(p, n) == n % p.period < p.window

\* G5. A spend names the current transaction even when it was created
\* earlier in this very block. The legacy format had no spend field.
NamesCurrentTx(p, n, bond, action) ==
    IF n < p.txids THEN action.spends = "-"
    ELSE bond.state # "Missing" /\ action.spends = bond.tx

ValidAction(p, n, bond, bank, a, pastUnbond) ==
    /\ n >= p.staking
    /\ CASE a.kind = "Create" ->
                /\ bond.state = "Missing"
                /\ StakingDay(p, n)
                /\ n < p.split \/ a.powerOfTen
         [] a.kind = "Convert" ->
                /\ bond.state = "Missing"
                /\ 0 < a.amount /\ a.amount <= bank
         [] a.kind = "Retarget" ->
                /\ NamesCurrentTx(p, n, bond, a)
                /\ bond.state = "Active" /\ a.source = bond.target
         [] a.kind = "Unbond" ->
                /\ NamesCurrentTx(p, n, bond, a)
                /\ bond.state = "Active" /\ StakingDay(p, n)
                /\ n >= bond.created + p.delay
         [] a.kind = "Withdraw" ->
                /\ NamesCurrentTx(p, n, bond, a)
                /\ bond.state = "Unbonding" /\ StakingDay(p, n)
                /\ n >= bond.unbonded + p.delay
                /\ a.amount = bond.value
                /\ n < p.finality \/ pastUnbond

\* G7 follows from the states above: an unbonding bond can only be
\* withdrawn after the positive delay. A withdrawn key is never fresh.
=============================================================================
