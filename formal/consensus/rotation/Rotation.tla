----------------------------- MODULE Rotation -----------------------------
EXTENDS Choices
CONSTANTS MaxRoster, MaxHeight, MaxStart
VARIABLES n, height, start

\* P-083's arithmetic lemma, with a fixed ordered roster. In any N consecutive
\* rounds, translating the round residue by the height and start visits each
\* residue once. This says nothing about whether those rounds overlap in time
\* or whether their designated proposers are available.
Init == /\ n \in 1..MaxRoster
        /\ height \in 0..MaxHeight
        /\ start \in 0..MaxStart
Next == UNCHANGED <<n, height, start>>

EverySeatOnce ==
    {Proposer(height, start + offset, n) : offset \in 0..(n - 1)} = 1..n
=============================================================================
