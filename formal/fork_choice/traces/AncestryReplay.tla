------------------------- MODULE AncestryReplay -------------------------
EXTENDS Finality
CONSTANT Rows
VARIABLE row

Init == row = 1
Next == IF row = Len(Rows) THEN UNCHANGED row ELSE row' = row + 1

ObservedC1 == CitationsOnOnePath(Rows[row].refs, Rows[row].path)
ObservedC4 == SnapshotsOnOnePath(Rows[row].refs, Rows[row].path)
==========================================================================
