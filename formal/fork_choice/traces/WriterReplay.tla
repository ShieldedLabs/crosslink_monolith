--------------------------- MODULE WriterReplay ---------------------------
EXTENDS FinalizedPrefix

\* One state per writer observation with a defined marker. Each row carries
\* the original sequence number, the recorded fin and the best-chain suffix
\* reconstructed from parent hashes down to the height of fin.
CONSTANT Rows
VARIABLE row

Init == row = 1
Next == IF row = Len(Rows) THEN UNCHANGED row ELSE row' = row + 1

\* The same pass condition as in ForkChoice. An equal-height sibling fails.
ObservedF1 == FinalizedPrefix(Rows[row].chain, Rows[row].fin)
===========================================================================
