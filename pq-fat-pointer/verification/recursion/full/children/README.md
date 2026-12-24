# Constraints for each child of the full recursive proof

These proofs cover local obligations inside the two-child circuit. The
[flat verifier theorem](../../../compact/v5/named-roster/README.md) gives
the target acceptance decision for each child.

| Requirement | Evidence |
| --- | --- |
| REC-01 · Strict quorum for the child's own bitmap | [Extracted quorum correspondence](QuorumEntry.lean) covers all rosters of up to 1,024 seats, with full 64-bit stake weights, including zero stake and exactly two thirds. [Arithmetic](FullQuorum.lean) proves the 74-bit accumulators, their capacity and the terminal 75-bit borrow. |
| REC-09 · Child transcript squeeze | [Extracted squeeze](ReaderSqueeze.lean) proves initialization, every slot write, exact block count and order, the step key, both output halves and a cleared pending queue. [Byte correspondence](ReaderBytes.lean) matches the independent transcript frame, given the keyed gate's output contract. [Keyed hash correspondence](KeyedCorrespondence.lean) connects that contract to the extracted hash scheduler and exact 14-word gate input, and passes the remaining functional premise to the emitted full-output compression gate. [Transcript model](FullTranscript.lean) also checks rollover, digest observations, the submitted nonce gate and first-query reuse. |
| REC-10 · Preserve repeated queries and row order | [Switches](FullSwitch.lean) prove that a Boolean switch permutes its two wires, keeps one output per occurrence and restores order when the switches run backwards. [Adjacent queries](FullNeighbours.lean) prove that an equal parent address requires equal ordered hash inputs, and an equal full address requires equal leaf words. |
| REC-11 · BLAKE3 output binding | [Upper output model](FullUpperBinding.lean) proves disjoint four-word allocations and the projection and accumulation identity, with repeated indices included. |
| REC-13 · Standalone child size | [Byte accounting](FullBound.lean) bounds the modeled named-roster child by 569,980 bytes for every supported shape, even charging each occurrence a full authentication path. This covers the 88-byte roster rows, 80-byte hints, front reads and Merkle paths. The figure is a child budget. |

The quorum model uses the exact source-projected roster loops. The
pinned translator cannot handle the wire's nested borrow, the mutable
enumerated iterator or the current range trait, so the projection
erases the wire lifetime and replaces the two bounded loops with forward
index loops. The gate operations, row order, selected-seat test and two
accumulator widths come from the Rust source. The mathematical
interpretation checks assignments and records a failed constraint as
rejection. The projection takes the public bitmap callback and the
field-gate interpretation as interfaces to the parent circuit.

The squeeze projection reads the live Rust method. It interprets a wire
as a 64-bit word, leaves unrelated Reader fields outside the model and
uses an equivalent exclusive range because the pinned translator does
not model inclusive slice end indices. The keyed operation is an
explicit interface. The byte theorem checks the exact frame, even when
padding crosses a block boundary, and derives the expected output
halves when the interface satisfies the independent BLAKE3 result.
The keyed hash projection keeps the input words, call order, and
original flag calculation. It uses equivalent inequalities for the
inclusive length test and the narrow value of each wire. The checked
call layout is four chaining words, eight message words, one counter,
then byte count and flags. The proof covers every supported nonempty
frame, both output halves, and the BLAKE3 result conditional on the
underlying compression gate's functional correspondence. That final
gate premise still needs a link to the emitted constraints.
[Observation correspondence](ObserveCore.lean) verifies the tagged
slot, cursor and sticky validity flag for the three tape cases. Missing
data records a rejected witness while count mode uses zero limbs.
Present words are checked for zero padding above the observation width.
[Digest, challenge and grinding correspondence](ObserveChallenge.lean)
checks the two observations for a digest, the cache transition and the
exact submitted nonce test. It delegates squeeze to the checked reader.
These proofs start with the normalized three-limb private scalar tape.
The global order of observations, the binding of that tape to the
standalone child parser and the actual pack gates remain to be linked. The upper output identity still needs a link to actual
allocated offsets in the emitted circuit.

The switch, adjacency and budget theorems are Lean models tied to the
listed Rust source revisions. Connecting them to the actual emitted
wires, the BLAKE3 checks, witness serialization and the parent verifier
remains open. Declaration-level review of REC-01, REC-09 through REC-11 and REC-13 is
still pending.

## Replay

Use the output directory of a successful stock run of
[the flat audit](../../../compact/v5/named-roster/README.md#replay)
with `--reduction`.

```sh
bash check.sh /absolute/stock-flat-reduction /absolute/new-child-audit
```

This regenerates the quorum, squeeze, keyed hash and observation projections with pinned Charon and Aeneas,
rebuilds the local Lean modules, and freshly replays the entire audit
closure in the official kernel. The production source pins, projected
modules, source digests and audit log identify what was checked.
