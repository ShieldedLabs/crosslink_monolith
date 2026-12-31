---------------------------- MODULE RewardsReplay ----------------------------
EXTENDS Rewards, Wide
CONSTANT Rows
VARIABLE i
Init == i = 1
Next == IF i = Len(Rows) THEN UNCHANGED i ELSE i' = i + 1

ObservedRewards == RewardsPaid(Rows[i])
===============================================================================
