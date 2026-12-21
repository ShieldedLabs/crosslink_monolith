----------------------------- MODULE Slashing -----------------------------
EXTENDS Staking

\* # Slash forks
\*
\* ## W1. A bond exposed in the window cannot exit before the burn
\*
\* p is the staking calendar and activation starts a staking day. The
\* bond was active at the END of x. Unbonding therefore occurs strictly
\* later. Ignore WD5 here since it can only delay withdrawal.
Window(p) == 2 * p.period - p.window

CanExit(p, x, u, w) ==
    /\ x < u /\ StakingDay(p, u)
    /\ u + p.delay <= w /\ StakingDay(p, w)

NoEarlyExit(p, activation, x, u, w) ==
    (x + Window(p) >= activation /\ CanExit(p, x, u, w)) => w >= activation

\* ## BB1–BB3. Exposure of one bond, using the activation block's ancestry
\*
\* Each entry describes a block on that branch. delegated means active
\* on a terminated finalizer at block end. left means at least one move
\* FROM such a finalizer, even if the bond only visited it in this block.
\* The first block contributes its end state only. Activation is excluded.
Exposed(p, activation, history) ==
    \E i \in DOMAIN history :
        LET b == history[i]
        IN /\ b.height < activation
           /\ \/ b.delegated /\ b.height + Window(p) >= activation
              \/ b.left /\ b.height + Window(p) > activation

BurnStatus(p, activation, history, before, after) ==
    after = IF Exposed(p, activation, history) THEN "B" ELSE before

\* BB4 and BB6. Empty the terminated lockboxes before any transaction.
\* Burned balances remain in the pool they belonged to. BB5 is the
\* termination test on Convert in ValidAction, including later blocks.
LockboxBurn(terminated, before, after) ==
    after = IF terminated THEN 0 ELSE before

BurnAccounting(before, after) == before = after
=============================================================================
