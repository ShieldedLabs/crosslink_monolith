---------------------------- MODULE RewardsReplay ----------------------------
EXTENDS Rewards, Wide
CONSTANT Rows
VARIABLE i
Init == i = 1
Next == IF i = Len(Rows) THEN UNCHANGED i ELSE i' = i + 1

\* Before FeaturenetUpgrade1 Zebra used a different per-bond split.
\* In that era check the subsidy, the miner's share and conservation.
ObservedRewards ==
    LET r == Rows[i]
    IN IF r.split THEN RewardsPaid(r) ELSE Issuance(r) /\ Conservation(r)
===============================================================================
