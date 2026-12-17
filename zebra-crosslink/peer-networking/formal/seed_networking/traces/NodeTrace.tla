------------------------------ MODULE NodeTrace -----------------------------
\* Replay every row once. NodeTrace.cfg checks the six imported predicates
\* at each position, including the final timestamp of a silent interval.
EXTENDS NodeObservations

Init == row = 1
Next == IF row = Len(Rows) THEN UNCHANGED row ELSE row' = row + 1
=============================================================================
