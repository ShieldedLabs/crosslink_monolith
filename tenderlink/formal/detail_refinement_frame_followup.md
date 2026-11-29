# Arbitrary-frame final attempt — issue #428

Additive evidence after voting-group commit
`8b85cae5c0f48cc9422ce2ec332cea8a85f9774f`. The earlier report, manifest, sources and
successful proof receipts remain unchanged.

## Outcome: TIMEOUT / INCOMPLETE, not a counterexample

A final 420-second query checked the complete original `arbitraryFrame` alternative
against the whole `inv AND projection AND decisions` postcondition. It used the
already tested constructive/pointwise artifact; no model, generator, step guard,
property or domain changed for this attempt.

- One initializer and one next transition were recognized.
- The initializer was enabled; State 0 passed.
- The original arbitrary-frame next transition was explicitly enabled.
- State 1 invariant checking started, but did **not** complete before the cap.
- Timeout exit **124**, measured child wall time **420.4493932329933s**, peak child
  RSS **4,862,472 KiB**. There is no terminal `NoError`, completed State 1 result or
  protocol counterexample.

Evidence: `results/followup-detail-frame-full/console.log` and
`results/followup-detail-frame-full/raw/detailed.log`; raw solver input and duplicate
Apalache diagnostic output are retained unchanged. Boundary timestamps are UTC;
Java log timestamps are host local time (UTC+1).

The selected branch still enumerates the original zero-to-five-record packet,
including repeated vote records, all original header/presence/form/status choices,
and either eligible correct recipient. Four members, weights `[3,3,1,1]`, faulty
members `{2,3}`, two honest participants, rounds `{0,1}` and both nonnil values
`{1,2}` remain unchanged. All candidate-admissible histories, not only reachable
histories, remain admitted. The pointwise helper argument supports only the whole
typed postcondition, as explained in `detail_refinement_followup.md`.

**The completed result remains exactly the four-alternative voting-group theorem.**
Whole-`fullStep` induction, local-eight preservation and arbitrary-frame
preservation/projection remain unproved. No stronger conclusion follows from this
timeout. The four complete full-post proof receipts are under:

- `results/followup-detail-pvready-full-v2/`
- `results/followup-detail-pvtimeout-full/`
- `results/followup-detail-polka-full/`
- `results/followup-detail-nilpc-full/`

## Reproduction

From the repository root, choose a new output directory:

```sh
sh tenderlink/formal/detail_refinement_check.sh \
  tenderlink/formal/results/followup-detail-frame-rerun \
  tenderlink/formal/results/followup-detail-groups-pointwise/detail_refinement_optimized.tla \
  DRFrame DRFullPost 420
```

The existing runner records the exact command, input/executable hashes, terminal
status and peak child RSS. It uses Apalache 0.62.4, Java 25,
`JVM_ARGS='-Xmx3g -XX:ActiveProcessorCount=2'`, `TMPDIR=/var/tmp`, a shared acquisition
of `/home/sam/.cache/serenum_release/memory-perf.lock`, `--length=1`,
`--smt-encoding=oopsla19`, `--no-deadlock`, and a ten-second kill grace. Disabling
deadlock reporting for the selected action does not supply a preservation proof;
explicit enabledness in the raw log supplies the nonvacuity evidence only.

The last owned JVM resource snapshot is in
`results/followup-detail-frame-resources.log`; final ownership inspection is in
`results/followup-detail-frame-ownership.json`. No owned verifier remains. No
server was started or borrowed. No additional heavy verifier was launched after
this attempt.

The additive checksum manifest is `results/followup-detail-frame-SHA256SUMS`.
It pins the reused artifact, transformers, original sources, tool provenance and
new evidence without rewriting the original 134-file manifest. Verify both:

```sh
sha256sum -c tenderlink/formal/results/followup-detail-SHA256SUMS
sha256sum -c tenderlink/formal/results/followup-detail-frame-SHA256SUMS
```

Only evidence/report files changed in this additive commit; no code change
requires a new protocol or encoding test run. Manifest verification and explicit
raw-log outcome checks are recorded in `results/followup-detail-frame-audit.log`.
