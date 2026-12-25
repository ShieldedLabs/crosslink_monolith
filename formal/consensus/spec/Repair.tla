----------------------------- MODULE Repair ---------------------------------
EXTENDS Naturals

\* Proposed ZIP alternative, one ordered correct pair at a fixed height.
\* The source retains a proposal for the round, or a decision until height
\* change. The receiver stays undecided for this entire service window.
\* The existing periodic route remains permissible. Guided replaces proactive
\* proposal and decision resends only. Own vote replay remains mandatory.
\* Both routes preserve signed bytes and all validity checks. A reply may
\* repackage evidence without signing a different choice.
VARIABLES route, need, elapsed, evaluated, offered, admitted, verified, processed
CONSTANT Window

\* Each witness names the actual exchange within this window. Zero means
\* absent. A Guided evaluation requires a truthful post-boundary snapshot
\* in a fresh authenticated request, admissible at evaluation. The receiver
\* can process an already offered late reply after its request lease expires.
\* A grant, an acknowledgement and a partial body supply no processing witness.
Complete == /\ processed # 0
            /\ processed = verified /\ verified = admitted /\ admitted = offered
            /\ (route = "Periodic" \/ offered = evaluated)

\* NoGap is a genuine planner result at a valid evaluation. It discharges
\* only the evaluation obligation, never a claim of useful delivery.
Satisfied == IF need = "NoGap"
             THEN route = "Guided" /\ evaluated # 0
             ELSE Complete

\* The window belongs to the pair. Renewals and changes of token cannot
\* restart it. Apply separately to every window inside the retention scope.
\* elapsed counts service opportunities, not wire or wall-clock time. A time
\* deadline additionally requires a bound on gaps between those opportunities.
ByWindow == elapsed = Window => Satisfied
=============================================================================
