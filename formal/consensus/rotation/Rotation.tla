----------------------------- MODULE Rotation -----------------------------
EXTENDS Choices, TLC
CONSTANTS MaxRoster, MaxStart
VARIABLES n, order, start

\* P-083's arithmetic lemma, with a fixed roster. Whatever order a height draws,
\* any N consecutive rounds visit each seat once, since the order repeats. This
\* says nothing about whether those rounds overlap in time or whether their
\* designated proposers are available.
Init == /\ n \in 1..MaxRoster
        /\ order \in Permutations(1..n)
        /\ start \in 0..MaxStart
Next == UNCHANGED <<n, order, start>>

EverySeatOnce ==
    {Proposer(order, start + offset) : offset \in 0..(n - 1)} = 1..n
=============================================================================
