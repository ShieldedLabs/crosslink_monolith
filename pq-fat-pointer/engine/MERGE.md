# One recursive certificate for several full votes

The v3 `merge` engine joins two to eight [flat](FLAT.md) proofs. A
2-to-1 merge consumes two complete signed votes and produces one
certificate. For the [full benchmark](BLAKE3.md) the votes each have
1,024 real BLINCS-128 signatures. No signing key, signature file or
child proof is required for parent verification. The verifier does need
the ordered public statements, including each vote, seat count, roster
commitment and bitmap.

A parent proves the WHIR authentication and row equations of its children
in one packed BLAKE3 argument. The public portions of each child reduction
remain in the certificate and are checked natively. Verifier work and
certificate size therefore depend on the number of children. This
implements one level of recursion. A parent cannot be fed to `merge`
as another flat proof. The protocol has no zero-knowledge guarantee.

## Run it

Start in `pq-fat-pointer/engine`. These example keys are public. Use a new
directory for the outputs. Substitute 1024 for 8 to run full votes.

```sh
./setup.sh
cargo build --locked --profile release-lto --bin crosslink-engine
cargo build --locked --release --manifest-path ../statement/Cargo.toml --example fixture
bin=target/release-lto/crosslink-engine
d=$(mktemp -d)
for h in 10 11; do
    ../statement/target/release/examples/fixture 8 "$d/$h.batch" "$d/$h.public" "$h"
    "$bin" flat prove "$d/$h.batch" "$d/$h.proof"
    "$bin" flat verify "$d/$h.public" "$d/$h.proof"
done
"$bin" merge prove "$d/parent" "$d/10.public" "$d/10.proof" "$d/11.public" "$d/11.proof"
"$bin" merge verify "$d/parent" "$d/10.public" "$d/11.public"
```

Use `--log-inv-rate N` before the command on **all** invocations to
choose profile 1 through 4. The default is 1. The parent and its children
use that same profile. Children must have the same stack dimension
`mu`. Lane counts can differ. The verifier derives the actual layout for
each child from its statement. For several jobs in one process use
`merge prove-many ARITY OUTPUT PUBLIC PROOF ... OUTPUT PUBLIC PROOF ...`.
Output files must be new. Each job gets a new transcript, checked inputs
and its own parent. Only the plan dimensions and process are reused.

Each child must meet the strict stake quorum on its own. Repetition is
allowed and never adds stake to another vote. Consensus must supply the
expected statements and enforce any distinct-vote or height policy.

## What goes into the certificate

The [encoder and verifier](src/flat/recursion.rs) share a fixed format.
All integers and field limbs use little-endian encoding.

* The eight-byte tag is `CLB3MR03`. The caller supplies arity and profile.
* In statement order, a byte indicates whether to reuse the first roster,
  followed by a four-byte length and that many bytes of the flat proof
  up to its Merkle openings. Reuse omits exactly the roster bytes. A
  verifier reconstructs the roster and checks it against the statement
  before using the reduction.
* After **each** prefix comes one 24-byte extension-field scalar per
  nonfinal WHIR level. The verifier derives this count from the profile
  and stack size. There is no supplied scalar for the last level.
* The rest is a single packed proof of the children's opening relations.
  Its transcript binds the profile, arity, ordered length-delimited
  statements and length-delimited records, including the tag, flags,
  prefixes and every scalar. The verifier consumes the whole proof.

The flat and merge transcript labels are distinct. Earlier mixed-hash
proofs must be regenerated. This verifier does not negotiate the format
from untrusted bytes.

## How the proof works

1. The prover checks the complete flat proofs, obtaining authenticated
   WHIR rows and siblings. The parent verifier replays each public
   reduction, including statement admission, Fiat–Shamir challenges,
   sumchecks, grinding, out-of-domain claims and the terminal identity.
   The [same WHIR walk](blake3-whir.patch) supplies the root, sampled
   positions and fold weights for each level on both sides. A deferred
   walk alone can never establish acceptance.
2. [The tree builder](src/flat/recursion/tree.rs) sorts distinct queried
   indices per tree and shares common nodes. Each parent input is pinned
   to its computed child on the correct side or supplied as a private
   sibling. Each root is pinned to its commitment. Leaf and node keys
   differ. The public layout fixes a zero chunk counter, 64-byte block
   length and the standard keyed BLAKE3 flags for each call. Full leading
   zero blocks are absorbed into a public chaining value. Any remaining
   zero words are constrained in the first active block.
3. The same message words used in the leaf hashes enter the row checks.
   A fold combines adjacent values as `x + a * (x + y)` in characteristic
   two. At level zero the public coefficients are reversed to match the
   committed lane order. At deeper levels each extension lane expands
   into three base-field words. Write `r_i` for the resulting dot product
   for sample `i`. A nonfinal level proves `sum_i w_i r_i = b`, where
   the query weights come from the child transcript and `b` is the
   recorded projection used by the public continuation. The last level
   checks every `r_i` against its expected residual polynomial evaluation.
   Repeated positions share a digest and keep every coefficient.
4. The parent commits its own trace. The verifier checks the same
   [compression, packing and opening reductions](FLAT.md) as in a flat
   proof with a different set of wiring equations. Random weights combine
   tree connections and row checks. Their dot-product sumcheck is bound
   to that same committed trace. No general VM interpreter or separate
   proof verifier executes inside the parent circuit.

[MergeAuth.lean](../formal/MergeAuth.lean) proves deterministic identities
for the path, prefix, encoding and row split. The [recursive verification
guide](../verification/recursion/README.md) connects these lemmas to an
ordered forest, an independent Lean envelope reader, reconstruction of
standalone opening bytes and a conditional interactive link bound.
See the [review queue](../verification/recursion/REVIEW.md) and
[security scope](../formal/SECURITY.md) for the assumptions and the
missing end-to-end result.
