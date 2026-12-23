# Independent machine-arithmetic and retention boundary review

**Verdict: no proof/harness defect found in the pinned scope.** The claimed
source-slice results and generic retention theorems survived independent checks.
They still do **not** establish whole-engine Rust refinement or backend durability.
In particular, production-width symbolic integers do not remove finite structural
bounds, and the callback theorem requires an actual publication fence.

Review completed locally on 2026-11-29, starting from reviewer commit
`3299b3949e28a5267b70e06ed5318df62fd7eb75`. This is a new review, not an amendment
to `PROOF_REVIEW.md`. No production code, shared README/package files, shared
`SHA256SUMS`, author sources, or previous review artifacts were changed.

## Frozen inputs and observed results

| Scope | Pinned author commit / observation |
|---|---|
| `MACHINE_ARITHMETIC.md`, extractor, two harness templates, tests, generated program and original results | `9296135dc7b0a305eec5c75516a532819013b8aa`, arithmetic worktree |
| `retention_unbounded_pool.lean`, `retention_unbounded_callbacks.lean`, `RETENTION.md` | `18b7e86d3e1d8b2174ac393018485d51864042be`, retention worktree |
| Extraction unit tests | Independently ran the unchanged tests in a private source mirror: **4/4 PASS**. |
| Exact generated input | Regenerated Rust **and** extraction JSON are byte-identical to the author's retained files. Independently checked **17 exact source line ranges**, including the complete PV closure and PC branch, without reusing the extractor's brace scanner. |
| Kani/CBMC | Independently ran **all 13 frozen harnesses: 13 PASS, 0 failures** with Kani 0.68.0 / CBMC 6.11.0, one harness worker, default checking categories enabled. This was not a Rust test-suite run. |
| Per-property audit | **4,068 checks:** 4,019 Success, 49 Unreachable; no failed/undetermined/error result. All **49 harness assertion sites** are Success, not Unreachable. All **8 explicit unwinding properties** surviving translation are Success. |
| Lean author modules | Fresh-source elaboration of both modules with Lean 4.19.0, **`-t0 -j2` PASS**; no author-provided oleans used. |
| Independent Lean fixtures | Fresh-source build plus `boundary_review.lean`: **PASS**, including temporal watermark/birth corollaries, unpublished height rollback, aliases, and the spare-capacity qualification. |
| Axiom audit | Final printed closures contain only `propext`, `Classical.choice`, `Quot.sound`, or subsets. No proof-bypass declaration/token found in the two author sources. |
| Input stability | All 18 recorded author input hashes were rechecked unchanged after verification. |

Functional verification used the shared admission lock
`flock -s -w 120 /home/sam/.cache/serenum_release/memory-perf.lock`, outer timeouts
at most 600 seconds, and no overlapping proof jobs. Compiler/prover processes had
a 4 GiB address-space cap; Kani used one worker and Lean at most two threads.
No performance measurement, toolchain installation, global configuration change,
node operation, key access, network peer, attack reproducer, or Rust suite was run.

## 1. Extraction and machine-width scope

### What was actually submitted

`machine_arithmetic.py:25–36` uses a unique marker and a simple brace counter.
This is **not a Rust lexer**: braces inside future strings/comments could require
review of a changed extraction. For these pinned bytes, the independent exact
line-range checks and complete regenerated-file comparison establish that the
intended arithmetic/branch text was retained. Hashes do not make extraction a
general verified transformation.

The constructor keeps the complete validation/checked-accumulation prefix through
`engine.rs:144`, replacing only its hashing/construction suffix. Key decoding is
intentionally permissive. The PV closure (`core.rs:644–662`) and PC block
(`core.rs:672–716`, including the closing brace) are unchanged. The group guard
retains its real duplicate scan **before** unchecked `weight += ...`, and both
actual `Votes` iterator implementations are present. Exact round/generation
increment snippets are wrapped, not replaced with mathematical integers.

The wider `u128` expressions are expectations or input premises. They do not
replace the `u64` operations being checked. The verification target is x86_64;
these checks are not a claim about every possible Rust target/layout.

### Assumption and structural-bound audit

| Harness family | Full-width part and exact qualification |
|---|---|
| Quorum / witness | Arbitrary `u64` total and weight, assuming `3*total` fits. Short-circuit rejection when weight exceeds total is checked; zero total is also admitted by this local harness. Positivity of a real roster is a separate constructor condition. |
| Constructor | Four arbitrary `u64` weights, four fixed distinct keys, fixed valid timeout ordering/positive size/rho, permissive key decoder. The iff result is for this extracted prefix/glue, **not arbitrary cryptographic constructor acceptance or arbitrary roster length**. |
| Unique-subset step | Arbitrary safe total/accumulator/next weight, with `accumulated <= total` and `next <= total-accumulated`. This is the arithmetic induction step conditional on fresh-member bookkeeping. It does not prove every engine sum maintains those premises. |
| Group duplicate guard | Four arbitrary positive weights with safe sum, in-range signer sequences of length 1–4, fixed current PV Row content; Dense or fully populated Rows. Repetitions remain symbolic. No empty/oversized group, absent Rows entry, other certificate-kind threshold, signature correctness, or verified-outer shortcut theorem is obtained here. |
| Round/chain codec | Arbitrary rounds/heights/kind bits where stated; all public-key/value bytes in the standalone codec roundtrip. Chain boundary uses one fixed member/signer and PV/PC only. The 31-bit round and nonzero admitted nonnil-ID restrictions are actual format/admission restrictions, not hidden sampling. No native hashed-tail/hash-collision theorem follows. |
| Checked increments | Every `u64` current value; maximum exhaustion and unchanged generation on failed assignment. This does not roll back earlier body writes or prove transaction/error semantics. |
| Timeout | Every `u64` base/increment/round for `at(0, round)`, with exact widened result. It is the propose-timeout branch, not arbitrary selection of distinct timeout fields. |
| PV choice | Arbitrary optional lock/valid rounds and IDs/statuses with one optional slot. Accepted header round equals current round; valid round is strictly older; `justified` implies the supplied polka witness when relevant. The nonnil branch really reaches its assertions. |
| PC branch | Arbitrary current/lock/valid rounds, IDs, row weight, safe total, all five steps and validator/observer flag, with one optional slot. `quorum(row_weight)` implies the supplied matching current-polka fact. Existing intents/VC/emitted state are initialized empty; only this branch's newly produced semantic vote is observed. |

The Boolean polka witnesses in PV/PC are **interface premises**, not independently
verified evidence objects. To use these implications with the agreement kernel,
“polka” must mean a genuine quorum of matching authenticated votes for the **same
value, round, height and authorized context**. The Kani wrappers neither construct
that certificate nor import the Lean kernel predicate. Their lock/witness
predicate correspondence is manually reviewed.

Likewise `commit`, `stage_selected`, `materialize`, and `emit_vote` are semantic
shims in the PC wrapper (`machine_arithmetic_guards.rs:39–48`), not proofs of
storage, signature provenance, failure behavior or the entire drive loop. The
scope is correctly conditional; no result is promoted to actual signing safety.
The one-slot mock and four-member harnesses do not yield arbitrary-roster engine
refinement merely because their integers and IDs are full width.

### Unwinding, reachability and result interpretation

No `--no-*checks`, `--prove-safety-only`, panic assumption, or function-contract
stub was used in the independent run. Regular output plus machine-readable output
was retained, not just the author summary. The explicit surviving unwind checks
include the PC control loop and group/constructor loops; all passed. Loops proved
away by translation do not necessarily leave separate unwind properties.

The constructor's regular output includes bounded `memcmp` diagnostics, but its
unwinding assertion succeeds: with the fixed distinct keys, comparisons need not
scan 32 equal bytes. That is consistent with this harness's restricted key domain,
not evidence that arbitrary key comparisons were checked at unwind 6. The 76-byte
codec comparisons use the author's corrected bound 77. PC's equality helper
explicitly compares **all 32 bytes**, allowing the actual control-loop bound 3
without weakening ID equality.

None of the 49 main harness assertions is classified Unreachable, including the
PV nonnil implication and PC emission/late-Precommit assertions. The 49 unreachable
checks are enumerated in `boundary-review-kani-audit.log`; they include library
paths and quorum/witness arithmetic unreachable from the **Row-only** group
harness. Those latter branches are checked separately by the quorum harness,
not silently counted as exercised by the group harness. This is not full branch
coverage of production Rust. The visible unsupported-construct warnings remain;
Kani's corresponding checks pass rather than permitting reachable unsupported
behavior. Tool/translation correctness is still trusted.

## 2. Generic pool theorem

`RetentionPool.Image` has arbitrary position, role and content types. Its
`Coherent` predicate links each active reference and optional intent to the
current contents. `Step.write` checks that a physical position is unreferenced;
attach/reserve capture the **actual stored content**, drop removes a role, and
finish transfers the saved intent. None of these transition constructors takes
`Coherent` or `Safe` as a premise. `step_safe` and `reachable_safe` derive those
facts from initialization and ordinary operational guards.

This is content **noninterference**, not semantic certificate admission. In
particular, attach can attach an arbitrary stored record; proving its bytes are
valid/authenticated/correctly associated is outside this theorem.

`certificate_spare` is exactly `Fin 4` positions / `Fin 3` roles and **no reserved
intent**. Aliased roles consume fewer positions. It is neither a three-body spare
guarantee nor an arbitrary capacity result. The independent fixture constructs
a coherent four-position image with three distinct references and an intent in
the fourth position, and proves there is no spare. Thus the no-intent condition
is consequential, not decorative.

A saved image contains its **own contents function**. `write` changes only the
workspace, even if a position is still referenced in the saved image but no
longer in the working image. That is deliberate snapshot semantics and a strong
backend/refinement obligation; it would be false for saved references that merely
alias in-place mutable backing bytes. The model does not prove the implementation
of that separation, atomic replacement, digest binding, or recovery decoding.

## 3. Callback identity and publication watermark

The callback model permits arbitrary finite retained-acquisition lists, duplicate
aliases, and an unbounded list of all exported tags. Heights, generations and
the never-restored ghost birth clock are `Nat`, with no execution-depth limit.
Headers have arbitrary type and may repeat exactly. Physical pool positions and
role eligibility are intentionally projected away.

### Invariants are derived, not transition assumptions

`Step` at `retention_unbounded_callbacks.lean:89–96` contains only:

- allocation from a positive next-generation counter, incrementing that counter
  and the ghost event clock;
- retention of records already retained (including reordered/duplicated aliases);
- reset to a strictly greater working height, clearing records/resetting generation;
- whole-image checkpoint or crash restoration;
- export of a retained acquisition **only when work equals saved**;
- stutter.

No `Safe`, `Unique`, `Watermark`, same-birth or no-ABA property is an action guard.
`Unique` follows because existing generations are below `nextGen`; a fresh
allocation cannot equal one of them. A newly exported tag gets its watermark
from that derived uniqueness/coherence and the publication fence. Allocation,
retention and reset preserve it; checkpoint/crash copy the image that already
satisfies it. `step_inv` performs these cases explicitly.

For every export, `Watermark` bounds **both** working and saved heights below by
the tag height. At equal height, each image's next generation is strictly above
the tag generation, and every retained record at that generation is the original
acquisition. Reset can restart at generation 1 only above that exported height.
The model does not falsely require all unpublished working heights or generations
to be monotone across crash.

`Matches` checks retained membership, height, generation and header, **not birth**.
`callback_same_acquisition` nevertheless proves equality of the entire acquisition,
including birth. `fresh_rejects_old_exports` then uses the newly incremented ghost
birth to distinguish a genuinely fresh allocation. Birth is an analytical event
ID, not an extra runtime guard or proposed persisted counter.

### Acceptance after crash is not a contradiction

An old callback may correctly match its original acquisition restored from the
saved image. The theorem does **not** say every old callback is rejected. Fresh
same-height reacquisition after a published tag has a later generation; fresh
higher-height acquisition may reuse generation 1 but has a different height.
If the first acquisition was never exported, crash may reuse its generation with
a new ghost birth. The author supplies reachable witnesses for all these cases
and for two simultaneous acquisitions sharing the exact header.

The independent `boundary_review.lean` additionally checks:

1. Every earlier export remains exported along any finite future `Step` path,
   retains a watermark in **both** images, and any future match has the same
   acquisition/birth.
2. An unpublished reset from a published height 0 image to height 9 may crash
   back to 0, with the original callback still matching its original birth.
3. A retained list containing duplicate aliases is reachable and accepts the
   original acquisition. No accidental distinct-list assumption is needed.

The author's missing-fence pure-function control really matches a different birth,
and is separately proved **unreachable under `Step`**. It does not prove that all
Rust/API callers enforce the fence.

## 4. Consequential remaining premises

The reviewed source mapping agrees with the conditional claims:

- `core.rs:517–523` public `Engine::body_tag` **does not flush**. A custom caller
  can obtain a tag without satisfying this model's export rule. The integrated
  `HostWork::schedule` fences at `runtime.rs:598–602` before tag creation at 643.
  This audit does not certify every downstream adapter or future export site.
- Actual callback admission checks current height, exact header/generation in
  SLOT/PEND, and status compatibility (`core.rs:528–551`). Header hashes require
  identity binding; a ghost symbolic header does not prove collision resistance.
  The list model permits more roles/aliases, not forged acquisitions.
- `Storage`'s contract (`engine.rs:590–601`) and `DurableStore::flush`
  (`durable.rs:285–325`) require preserved publication dependencies, complete
  atomic old-or-new replacement, survival of acknowledged state, and fail-stop
  after uncertain writes. The Lean crash rule restores the **latest saved image**;
  it does not model arbitrary old-backup rollback, torn/corrupt images, or recovery
  after a failed replacement. These are not discharged by the pool proof.
- A publication checkpoint may leave timer-only dirt. Work/saved equality in the
  callback model concerns its projected identity fields, not equality of every
  concrete descriptor byte. Establishing that projection remains a refinement duty.
- The Nat proofs and full-width arithmetic checks are separate artifacts. No
  machine-checked simulation connects all concrete allocations, aliases, error
  paths, exhaustion, recovery, admitted certificates, callbacks and exports to
  their transition systems. Existing global membership and provenance invariants
  cannot be inferred from isolated sum/witness premises.
- These are not agreement, external-validity, signature-security, host-context,
  whole-node memory, liveness or STP theorems. The previously reviewed
  `Local.Transition.barrier` continuation remains a Rust-to-kernel obligation;
  this review does not close it.

Lean's kernel/standard foundations and toolchain execution, Kani's Rust model and
translation, CBMC/solver, the standard library models, extraction/glue, and the
manual source-to-model interpretation remain trusted. The pinned Lean executable,
shared library, top-level standard-module artifacts and Kani compiler/driver/CBMC
are recorded; these hashes are provenance, not an independent toolchain proof.

## Evidence, failures and reproduction

- `results/boundary-review-extraction.log`: input commits/hashes, four tests,
  regenerated-file comparison, and independent line-range comparisons.
- `results/boundary-review-kani.log` and `.json`: full independent run, compiler
  warnings, all properties, command and official tool archive/executable pins.
- `results/boundary-review-kani-audit.log`: exact per-harness counts, all 49 main
  assertion outcomes, all explicit unwind outcomes, all unreachable checks.
- `results/boundary-review-verification.log`: final coherent fresh-source trust-0
  rebuild, source stability, toolchain hashes and final axiom closures.
- `results/boundary-review-lean.log`: initial author-module successes followed by
  **two reviewer-fixture tactic errors** (`decide` on a goal with a free variable;
  `simp` with no progress). That invocation failed and is not a pass. Its `sorryAx`
  diagnostics belong to failed elaboration, not the final fixture. The errors were
  repaired by explicit definitional reduction; `boundary-review-lean-retry.log`
  and then the fresh final build passed without `sorryAx`.
- `results/boundary-review-sha256.txt`: scoped manifest of this review's new files,
  separate from the shared manifest.

From the reviewer worktree root, prepare a **new** private mirror (no installation):

```sh
timeout 120 flock -s -w 120 /home/sam/.cache/serenum_release/memory-perf.lock \
  python3 tenderlink/formal/boundary_review_prepare.py \
    /var/tmp/d28-rust-arithmetic-20261129 /var/tmp/d28-retention-20261129
```

The helper refuses an existing `.boundary-review-work`; `--work` selects another
new directory inside this worktree. It never writes the author's source/results.
For the default directory, run the following inside the same resource admission
(`timeout 600 flock -s -w 120 ... sh ...`, `ulimit -v 4194304`):

```sh
LEAN=/var/tmp/d28-unbounded-20261129/tenderlink/formal/results/unbounded-toolchain/lean-4.19.0-linux/bin/lean
export LEAN_PATH="$PWD/.boundary-review-work/lean"
unset LEAN_SRC_PATH
for module in retention_unbounded_pool retention_unbounded_callbacks; do
  "$LEAN" -t0 -j2 --root="$LEAN_PATH" -o "$LEAN_PATH/$module.olean" \
    "$LEAN_PATH/$module.lean"
done
"$LEAN" -t0 -j2 tenderlink/formal/boundary_review.lean

TC=/var/tmp/d28-rust-arithmetic-20261129/tenderlink/formal/results/machine-arithmetic-toolchain
export RUSTUP_HOME="$TC/rustup"
export CARGO_HOME="$PWD/.boundary-review-work/cargo-home"
export TMPDIR="$PWD/.boundary-review-work/tmp"
mkdir -p "$CARGO_HOME" "$TMPDIR"
export LD_LIBRARY_PATH="$TC/rustup/toolchains/nightly-2026-08-21-x86_64-unknown-linux-gnu/lib"
export PATH="$TC/kani-0.68.0/bin:$PATH"
export RAYON_NUM_THREADS=2
unset RUSTFLAGS KANIFLAGS CARGO_ENCODED_RUSTFLAGS
kani-driver "$PWD/.boundary-review-work/tenderlink/formal/results/machine-arithmetic-generated.rs" \
  --output-format regular -j 1 -Z unstable-options --harness-timeout 240s
```

Use new log destinations rather than overwrite retained evidence. No author
oleans or installed/global toolchain defaults are needed. Later signing-order
follow-up files in the arithmetic worktree are outside this frozen review scope.
