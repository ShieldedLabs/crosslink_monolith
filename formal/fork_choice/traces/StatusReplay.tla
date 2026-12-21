--------------------------- MODULE StatusReplay ---------------------------
EXTENDS Finality
CONSTANT Rows
VARIABLE row

Init == row = 1
Next == IF row = Len(Rows) THEN UNCHANGED row ELSE row' = row + 1
ObservedS1 == ReportsFinal(Rows[row].query, Rows[row].finalized, Rows[row].answer)
===========================================================================
