------------------------- MODULE AgreementReplay -------------------------
EXTENDS Finality
CONSTANT Rows
VARIABLES first, second

\* Both node histories are already complete. Do not infer simultaneity
\* from file offsets. Fail separately when the premise is unavailable.
Views == {Rows[i] : i \in 1..Len(Rows)}
Sigma == Rows[1].sigma
ASSUME PrefixAgreement(Views, Sigma)
Init == /\ first \in Views /\ second \in Views
Next == UNCHANGED <<first, second>>
ObservedC3 == PowProtectsFinality({first, second}, Sigma)
==========================================================================
