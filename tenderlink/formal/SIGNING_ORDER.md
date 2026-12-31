# Tenderlink source-slice signing-order checks

This is a **local, reduced-interface source-slice proof**, not a whole-engine
refinement, physical durability theorem, cryptographic proof, or arbitrary
execution/non-equivocation theorem. No production file, shared Cargo manifest,
node, key, database, peer, or network service is changed or used.

## Source correspondence

`python3 tenderlink/formal/signing_order.py` copies the complete, unchanged Rust
bodies of the following methods from `tenderlink/src/engine.rs` into the template
`signing_order.rs.in`:

* `check`, `checkpoint`, `publication_checkpoint`, `commit`, `commit_with_header`
  and generic `finish`
* `current` and `own_current`
* `materialize` and `vote`

The harness checks votes only. It asserts that a vote commit never calls
`publish_proposal`. The archived results below refer to the original extraction.

The actual `Error`, `VoteKind`, `VoteKind::index`, `VoteContent`, and `Step`
definitions are also copied. Heights and rounds are production `u64`, signer
indices are `u32`, and IDs are `[u8; 32]`. Extraction records unique markers,
source line numbers, exact block SHA-256s, the complete source/template/driver
hashes, and the generated Rust hash in `results/signing-order-extraction.json`.
The generated Rust is retained at `results/signing-order-generated.rs`. The
three extraction tests check exact block copying/line numbering, missing and
duplicate marker rejection, and every requested source block/template token.
The simple brace extractor is trusted for these reviewed bodies; it is not a
general Rust lexer.

`start` is deliberately not extracted or proved. In particular this package
makes no claim that private `start` enforces monotone rounds, nor that a whole
engine retires every old-round resource. Lock preservation here concerns only
`vote`/`materialize` and the reduced descriptor below.

## Reduced interfaces and premises

* `Descriptor` retains height, round, step, three intent slots, an opaque optional
  `(u64, Id)` lock, and an opaque `u64` evidence token. The latter two stand for
  companion state that a **mock full-image flush** must preserve. Other actual
  descriptor fields, body/evidence storage regions, generations and recovery
  reconstruction are not represented. Equality with this reduced image is not
  a proof that the real backend fences every physical write.
* The store has a staged reduced descriptor and three OWN records. Successful
  `write_descriptor` changes the staged descriptor; successful `flush` copies
  the entire reduced descriptor and OWN image into durable mock cells. These
  are interface premises, not verified implementations of `Storage`.
  Publication flush can make this image durable but is intentionally **not**
  accepted by the audit as the full signing fence.
* Descriptor-write, full-flush, publication-flush, OWN-write, and signer failures
  are independently symbolic. Mock writes return Storage on failure, barriers
  return an opaque error mapped by the source to Storage, and signer failure
  returns Invalid. Descriptor failure can occur on write 1 or 2, or never.
  Storage error can leave the old or new durable image; the choice
  is symbolic and **neither success nor rollback is assumed**. The mock models
  whole old/new images, not torn or arbitrary corrupt physical sectors. In
  particular the failure model does not establish real backend atomicity.
* `Vote::try_sign` is an audit stub, not cryptography. It counts **invocations**
  before checking its symbolic signer failure; successful mock signatures have
  a separate counter. The stub asserts (rather than assumes) that the latest
  successful **full** fence follows the latest write and precedes invocation,
  that the complete reduced staged image is durable, and that the invoked
  content equals its current durable intent with the correct validator signer.
  Signature bytes, key parsing, signing validity and actual signed-byte formats
  are outside this proof.
* `insert_own` only counts insertion; `emit_vote` is an explicit mock publication
  barrier plus a publication counter. Actual row mutation, transport, sink
  callbacks, reentrancy and emission policy are not proved.
* Initial OWN records are supplied records with a **preexisting provenance
  premise**: a replay is not evidence of a new signing invocation, and the
  package does not establish that an imported/recovered OWN record was ever
  signed or fenced. Current matching OWN can replay without a new full flush.
  Current mismatching OWN is rejected; stale OWN does not suppress a new sign.
* Private `vote` and `materialize` do not themselves perform the public active
  check or always call `finish`. A clearly labeled adapter uses the extracted
  `check`, private call, and extracted `finish`. The terminal-error continuation
  theorem applies to that adapter. Proving every actual public caller uses this
  discipline is a separate source-correspondence obligation. `checkpoint` and
  `publication_checkpoint` independently use their actual `finish` calls.
* `finish` deactivates on Storage/Corrupt/Exhausted and never reactivates an
  inactive engine. It does **not** deactivate on Invalid, including the modeled
  signer error. That error has one invocation but zero successful signatures;
  this package does not falsely classify every error as terminal.

No premise assumes the assertion outcome, successful fence, immutable intent,
no-sign-on-error outcome, or non-equivocation.

## Symbolic domains and properties

All harnesses use default Kani memory-safety, overflow, assertion-reachability
and unwinding checks. The unwind bound is 33, including 32-byte ID comparisons;
a proof is accepted only if its unwinding assertions pass. There are no disabled
checking categories. Structural domains are intentionally small and explicit:
three fixed intent/OWN slots, one selected arbitrary kind, other initial intent
and OWN slots empty, one validator with every `u32` index or the observer sentinel
`usize::MAX`, and at most one vote operation followed by one continuation.
Initial descriptor height/round, ID bytes, lock round/ID, evidence token, requested
ID, selected initial intent's complete content, and selected initial OWN's complete
content span their full production bit widths. All three kinds and all five steps
are included. Optional values and all failure/uncertainty flags are symbolic.
The only `assume` calls bound finite fault selector domains (`0..=2`, `0..8`,
`0..6`); no semantic conclusion or failure outcome is assumed.

| Harness | Checked obligation |
|---|---|
| `materialize_arbitrary_intent_own_and_failures` | Exact intent after full fence at each signer invocation; malformed current intent rejects; current OWN mismatch rejects and matching OWN replays without resigning; observer cannot invoke; materialize leaves descriptor/lock unchanged; invocation versus successful signature counts. |
| `vote_immutable_existing_intent_and_nil_lock` | Existing validator intent cannot be replaced; different requested ID rejects; existing same-ID intent returns without signing (it is not revalidated here); nil PC and all other votes leave lock unchanged; any new invocation uses exact requested current content. |
| `failure_retires_and_blocks_continuation` | Derived Storage/Corrupt/Exhausted outcome deactivates; a subsequent guarded operation returns Inactive without more invocation, signature or durable mutation; signer Invalid has no successful signature. |
| `checkpoint_and_finish_error_classification` | Full and publication barrier errors map to Storage and deactivate; inactive calls reject; all seven Error variants and success preserve/classify activity exactly; finish never reactivates. |
| `reachable_new_signature_and_preexisting_replay` | No-failure case unconditionally succeeds, produces one invocation/signature/publication, then replays OWN with no additional signature. This checks the intended success path is not vacuous. |
| `reachable_failures_old_or_new_durable_image` | Each of six independently selected failure stages unconditionally reaches its expected error and exact invocation/signature count; first-write/full-flush failures exercise either old or new durable image. No assumption restricts the result. |

## Reproduction

Use the existing worktree-local official Kani 0.68.0 / CBMC 6.11.0 installation
and the release/toolchain provenance in
`results/machine-arithmetic-tool-provenance.json`. No installation or global
configuration change is needed. From the repository root:

```sh
python3 tenderlink/formal/signing_order.py --self-test
TC="$PWD/tenderlink/formal/results/machine-arithmetic-toolchain"
export RUSTUP_HOME="$TC/rustup" CARGO_HOME="$TC/cargo"
export LD_LIBRARY_PATH="$TC/rustup/toolchains/nightly-2026-08-21-x86_64-unknown-linux-gnu/lib"
export PATH="$TC/kani-0.68.0/bin:$PATH"
timeout 600 flock -s -w 120 /home/sam/.cache/serenum_release/memory-perf.lock \
  python3 tenderlink/formal/signing_order.py \
  --kani "$TC/kani-0.68.0/bin/kani-driver"
```

The driver uses at most two proof workers and a 240-second per-harness timeout;
`--harness NAME` selects one exact harness. No measurements are performed.
Compilation/proof execution is admitted by the shared host lock above. Local
extraction/self-tests do not compile or invoke the proof toolchain.

## Observed results

**PASS: 6/6 harnesses, zero failures**, Kani 0.68.0 / CBMC 6.11.0, completed
in a 174-second outer command. `results/signing-order-initial.log` records the
complete coherent run: 832, 833, 770, 254, 862 and 746 checks respectively
(4,297 total), with no check category disabled. The three extraction tests pass
in `results/signing-order-extraction-tests.log`.

Two specialized reachability harnesses report one unreachable check each. Both
were rerun successfully with full regular output, retaining every check:

* `results/signing-order-reachability-detail.log`: the unreachable check is an
  array bound inside the explicitly disabled OWN-error branch. All six semantic
  signer-order/content assertions are **SUCCESS**, not unreachable.
* `results/signing-order-failures-detail.log`: the unreachable check is the
  publication-counter increment after emission succeeds. Every selected scenario
  intentionally fails before that increment. It is reachable in the success
  harness above. Again, all semantic signer-order/content assertions are SUCCESS.

The four general symbolic harnesses have **no unreachable checks**. No timeout,
unsupported reachable construct, unwinding failure or unfinished check is counted
as a pass. The compiler's unstable-feature and elided-lifetime warnings are
retained in the logs; no warning was hidden. The scoped
`results/signing-order-SHA256SUMS` pins this package and the reused tool provenance.

Source pin: `tenderlink/src/engine.rs`
`6f4327316b86f5080aa06d1d97b037a99550f527995abb8b834f632145cc276c`.
Generated Rust pin:
`6b4b9e2bdc1b72822d4f13e673514f49d22ead0b030e8d99391ae8bce81a576f`.
The proof is complete only for the listed slices, finite structural domains and
mock-interface premises. The real storage implementation, actual public-caller
guard discipline, cryptography, recovery provenance, and `start` are unverified.
