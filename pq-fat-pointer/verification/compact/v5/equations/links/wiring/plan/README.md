# Composed signature-link table

Run check.sh NEW_OUTPUT with ChainStep.Layer and LinkRun.Control on
LEAN_PATH. Build the call, path, indexed quad and indexed WOTS chain
packages and the link, lookup, window and control packages first.

NativePlan.script constructs its own schedule. The initial vote key,
public-key switch, counters, fixed words, message copies, FORS leaves,
root aggregation, three upper layers and two final words appear in
the order of the flat builder.

* signature_ok relates the script to Algebra.signature for all identity,
  public-key and hint bytes, including arbitrary starting field weights.
  It constructs an ordered list of commands that replays on the same
  Evaluation sink, with every rule accounted for, and proves exactly 561
  calls. piece relates the resulting commands to Lookup.plan.
* callback runs the script from the original selected-signer inputs,
  with the modeled worker windows, checked field operations and finish.
  It proves equality to Algebra.linkMap for the x86 and Apple backends.
  Neither a supplied schedule nor a schedule equality is a premise.
* controller is equality of partial event readers, for up to 1,024
  signers. equations substitutes the composed signature-link table
  into the flat equations with the rest of the protocol shared.

The called Builder.call, indexed quad, indexed WOTS chain loops, path
step and Evaluation methods use the extracted Rust projections from the
preceding packages. The outer orchestration, loop sequencing, byte
decoding, FORS index extraction, numeric construction of the address
words, WOTS unranking, signer selection and iterator boundaries are
modeled in Lean. This does not prove correspondence of those remaining
Rust bodies, the compiler, hardware, transcript security or the prover.
The schedule fixture exercises the separate Rust implementation.
