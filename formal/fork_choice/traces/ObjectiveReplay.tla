------------------------- MODULE ObjectiveReplay -------------------------
EXTENDS Finality
CONSTANT Rows
VARIABLE i

\* Refuse a vacuous pass on different blocks, different TFCs or a
\* duplicated capture. The runner checks coverage of all four clauses.
ASSUME /\ Len(Rows) > 0
       /\ \A n \in DOMAIN Rows :
            /\ SameConsensusInput(Rows[n].left, Rows[n].right)
            /\ Rows[n].left.fin # Rows[n].right.fin

Init == i = 1
Next == IF i = Len(Rows) THEN UNCHANGED i ELSE i' = i+1
ObservedS2 == ConsensusIndependent(Rows[i].left, Rows[i].right)
==========================================================================
