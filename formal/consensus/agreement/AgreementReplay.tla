-------------------------- MODULE AgreementReplay ---------------------------
EXTENDS Agreement
CONSTANT Rows
VARIABLE index
Init == index = 1
Next == IF index = Len(Rows) THEN UNCHANGED index ELSE index' = index + 1

row == Rows[index]
votes == Ballots(row.events)
possible(phase) == PossibleCertificates(row.weights, Ballots(row.faulty), votes, phase)
polkas == possible("V")
certificates == possible("C")
outputs == {[round |-> v.round, value |-> v.value] : v \in {e \in votes : e.phase = "D"}}

ObservedUnique == UniquePolka(polkas)
ObservedBacked == DecisionHasPolka(polkas, certificates)
ObservedConsistent == SameDecision(certificates)
ObservedBarrier == LockBarrier(polkas, certificates)
ObservedOutputs == OutputsAgree(outputs, certificates)
=============================================================================
