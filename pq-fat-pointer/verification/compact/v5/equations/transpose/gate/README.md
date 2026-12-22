# Flat gate loop

After the transpose check run

    bash check.sh /path/to/adjoint-output /new/output

Use the same LEAN_PATH as the transpose check. This package works with the
actual FlatProtocol.Algebra.gateMap definition. It splits its two imperative
loops, proves the weighted sum on the ordered gate list, proves the memory
limbs use the correct array extracts, and identifies the 256-by-64 row
formed from slice values and little-endian equality weights.

The intermediate theorem algebra_gateMap takes a forward-wire equality
and a row-extraction premise. The specialized algebra_bias and
protocol_check discharge the row-extraction premise, including the empty
array in the bias case. The forward check discharges the remaining
forward-wire equality.
