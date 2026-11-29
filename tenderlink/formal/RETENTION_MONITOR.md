# Proof-only phase monitor for combined retention

**Combined retention induction remains UNPROVED.** Introducing a sound proof
monitor and passing its tests is not a preservation result. Required base,
closure and implication obligations are accounted separately below.

This follow-up uses `retention_combined_monitor.qnt` to avoid asking the checker
for a redundant invariant check at the arbitrary initializer. It does **not**
change an operational action, strengthen its guards, shrink the arbitrary-state
generator, or change the frozen two-sided validity oracle. Induction is not
established merely by introducing the monitor or passing its tests.

## Observed results

| Obligation/check | Result |
|---|---|
| Full monitored closure | **TIMEOUT**, 590s, exit124, `15:59:55–16:09:45Z`. One arbitrary initializer, all19 unchanged step alternatives, and one VC were accepted. Detailed output ends `Step #0, transition #0` / `Translating to SMT`; no `State 0` invariant outcome. `results/retention-monitor-full-closure.log` and `retention-monitor-server-1.log`. |
| Small monitored closure | **TIMEOUT / PARTIAL**, 590s, exit124, `16:12:43–16:22:33Z`. All19 alternatives and one VC accepted. Phase-masked State0 holds; State1 for compiled transition#0 holds at16:18:21Z. The State1 check for transition#1 was still unfinished at timeout. This is **not** preservation for all19 alternatives or completed induction. `results/retention-monitor-small-closure.log` and `retention-monitor-server-2.log`. |
| Independent implication to original safety | **NOT RUN in this follow-up** for either instance. The source-body correspondence check below is supporting evidence only, not the requested SMT implication. |
| Small ordinary init implies the actual candidate | **PASS**, one VC, 29.828s reported; `monitorRealInit`, `proofAtom`, depth0. This does not use the phase-masked predicate. `results/retention-monitor-small-base.log`. |
| SMT monitor negative control | **EXPECTED VIOLATION**, 26.236s reported, exit1. Test-only `callbackOK=false` initializer is outside the candidate: State0 has `didStep=false` and the masked invariant holds; State1 has `didStep=true`, `callbackOK=false`, and it is violated after an original installation transition. This is monitor validation, **not** a protocol/candidate counterexample. `results/retention-monitor-small-negative-control.log`. |
| Final scoped typecheck/test suite | **PASS**, typecheck plus **22 tests**: three monitor tests and six positive/two incomplete-candidate controls in each full/small instance, seed1/one sample. Exit0 at16:20:44Z. `results/retention-monitor-final-checks.log` records every exact command. |
| Existing nonvacuity/candidate controls | **PASS**, six positive and two abstract incomplete-candidate tests for each full/small instance. `results/retention-monitor-{full,small}-existing-tests.log`. |

The earlier full-domain base checks remain unchanged evidence, not new results
from this follow-up: rich-record 40.573s and scalar-column35.433s, as recorded in
`RETENTION_COMBINED.md`. The monitor's full run did not reach a point where the
phase could save an invariant query: it stalled while translating the arbitrary
initializer itself. It neither proved nor refuted preservation.

## Exact obligation

For either explicitly named imported instance, write `I(s)` for its existing
`proofAtom`, `G(s)` for its existing `arbitraryInit`, and `T(s,s')` for the
unchanged `retention.step`. The new Boolean variable has only this proof role:

```text
monitorInit(s,d)       = G(s) and d = false
monitorStep(s,d,s',d') = T(s,s') and d' = true
monitorProof(s,d)     = not(d) or I(s)
```

At depth zero the checked predicate is true because `d=false`. At depth one it
is exactly `I(s')`, because **every** original transition, including stutter,
is conjoined with `d'=true`. There is no current-`didStep` guard. Erasing the
Boolean from a monitored step returns the original transition, and every
original transition has exactly one extension with `d'=true`. Thus no original
step or invariant starting state is removed by this monitor.

The imported generator's inverse construction is unchanged: for any state
satisfying `I`, independently choose its finite scalar map columns, ghost sets,
and callback Boolean, then reconstruct that state. See
[RETENTION_COMBINED.md](RETENTION_COMBINED.md) for the full domains, predicate,
coverage argument, and prior results. Completeness of that handwritten generator
and correctness of Quint/Apalache remain trusted proof-construction boundaries.
A successful depth-one check would establish preservation for **all** generated
invariant states, not merely one-step executions from operational initialization.

This optimization does **not** establish the separate base or projection
obligations. In particular, checking `monitorRealInit => monitorProof` at depth
zero would be vacuous and is **not** a base check. The real base must check
`proofAtom` itself under `monitorRealInit` (or the imported ordinary `init`).
Projection must independently check the imported `projectionAtom`, namely
`proof => safety`; it cannot use the phase-masked predicate as its premise.

A read-only source correspondence check additionally compared both imported
`wf(x,clock)` bodies with the frozen `wellFormed(x)` body after substituting
only the free `birth` identifier with `clock` and deleting comments/whitespace.
Both were identical; the normalized body SHA-256 is
`cebe896bcdab4fcdb938133e34e8179471237f67b43153f674aed7048cbf2498`.
`results/retention-monitor-wf-correspondence.log` records that limited check.
It neither checks all of the projection formula nor substitutes for its SMT
obligation or an induction certificate.

## Bounds and premises

The full monitor imports the frozen scalar-column instance unchanged: heights
and rounds `0..1`, three body slots, four certificate regions, three active
roles, four allocated generations per height, ghost birth clock `0..6`, both
valid IDs `1,2` and invalid ID `3`, and both exact-header salts. Its tag powerset
ranges over all **576** admitted tag records. Unused body/certificate fields and
absent-reference payloads remain arbitrary within their original finite domains.

The separately named small monitor imports the already prepared smaller scalar
instance: height `{0}`, rounds `0..1`, the same three bodies/four regions/three
roles and three value IDs/two salts, three allocated generations, ghost birth
clock `0..3`, and the complete **108**-tag powerset. `MAX_H=0` disables higher
INIT by its original bound; this instance cannot establish height-reset safety.
Neither monitor replaces the old full or small source files.

Both retain the original **two-sided** oracle: Unknown for any value, Valid only
for valid IDs, and Invalid only for non-valid IDs. A semantically valid body
cannot receive a false Invalid answer. There is no claim under a merely
one-sided sound-Valid oracle. Original certificate admission, exact symbolic
identity, successful ordinary storage operations, trusted height transition,
and latest-whole-committed-image recovery premises remain in force. No quorum,
cross-node agreement, Rust refinement, physical-backend, machine-overflow,
unbounded-domain, networking or STP result follows here.

## Nonvacuity and controls

Each monitor module has three tests (one sample, seed `1`):

* Ordinary initialization sets the phase false and already satisfies the real
  candidate; the assertion explicitly includes `proof`, not only `monitorProof`.
* A chosen original `step` sets the phase true and satisfies the candidate.
  This is a seeded transition test, **not** exhaustive coverage of all choices.
* A test-only initializer with `callbackOK=false` deliberately violates the
  candidate. Its phase-masked predicate is initially true; after an unchanged
  original step it is false and the phase is true. This checks monitor wiring,
  not a reachable bad state or a counterexample to the real invariant generator.

The six prior deterministic positive traces and two incomplete-candidate controls
were also rerun for each imported instance. They still cover three distinct
retained body roles, exact-header slot reacquisition, stale callback rejection,
old-round pending callback acceptance after checkpoint/crash with an actual
decision publication, PC publication followed by a competing current SLOT, and
reserved-intent completion after recovery. The two abstract controls expose the
old candidate's missing output/image linkage and zero intent birth. Their bad
starting states are excluded by the strengthened candidate; these tests do not
prove those states unreachable.

## Reproduction setup

Run from the worktree root. Use fresh output names rather than overwriting the
retained evidence. Tool pins: Quint **0.35.0**, Apalache **0.62.4** (build
`7954daf`), OpenJDK **25.0.2**. The shared lock is admission coordination only;
it is not a proof premise. No package installation is needed.

```sh
export Q=/home/sam/dev/crosslink_monolith/tenderlink/formal/node_modules/.bin/quint
export A=/home/sam/.quint/apalache-dist-0.62.4/apalache/bin/apalache-mc
export JAVA_HOME=/usr/lib/jvm/java-25-openjdk
export PATH="$JAVA_HOME/bin:$PATH" TMPDIR=/var/tmp
export JVM_ARGS='-Xmx3g -XX:ActiveProcessorCount=2'
export JAVA_TOOL_OPTIONS='-XX:ActiveProcessorCount=2'

# First verify that port 8922 is unused; never borrow or stop another server.
ss -ltnp 'sport = :8922'
"$A" --out-dir=tenderlink/formal/results/retention-monitor-diagnostics \
  server --port=8922

# Run verifier commands in another shell with the same environment.
check() {
  flock -s -w120 /home/sam/.cache/serenum_release/memory-perf.lock \
    timeout -k10s 590s "$Q" verify tenderlink/formal/retention_combined_monitor.qnt \
    --server-endpoint localhost:8922 --verbosity 2 "$@"
}
check --main retention_combined_monitor_full --init monitorInit \
  --step monitorStep --invariant monitorProof --max-steps 1
check --main retention_combined_monitor_small --init monitorInit \
  --step monitorStep --invariant monitorProof --max-steps 1
check --main retention_combined_monitor_small --init monitorRealInit \
  --step monitorStutter --invariant proofAtom --max-steps 0
# Expected exit1 and a State1 counterexample: monitor-only negative control.
check --main retention_combined_monitor_small --init brokenMonitorInit \
  --step monitorStep --invariant monitorProof --max-steps 1

"$Q" typecheck tenderlink/formal/retention_combined_monitor.qnt
"$Q" test tenderlink/formal/retention_combined_monitor.qnt \
  --main retention_combined_monitor_full --max-samples 1 --seed 1 --verbosity 2
"$Q" test tenderlink/formal/retention_combined_monitor.qnt \
  --main retention_combined_monitor_small --max-samples 1 --seed 1 --verbosity 2
for instance in leaf small; do
  for main in "retention_combined_${instance}_tests" \
    "retention_combined_${instance}_candidate_controls"; do
    "$Q" test "tenderlink/formal/retention_combined_${instance}_tests.qnt" \
      --main "$main" --max-samples 1 --seed 1 --verbosity 2
  done
done
```

A timed-out client may leave a running request inside its Java server. Retain the
logs, verify the exact server PID/command/cwd/endpoint, and stop only that owned
server before another proof. Cleanup is not a successful proof result. Apalache
log timestamps use local time (UTC+1 here); the client evidence records explicit
UTC start/end stamps. Each 590-second proof used an outer harness timeout of
730 seconds so that the admission wait and kill grace could not be mistaken for
a proof timeout.

The effective Java option is `-Xmx3g`, a **heap** cap, not a total-process RSS cap.
The full server's sampled RSS before termination was 6,116,620 KiB; native solver
and other process memory are outside that Java heap bound. Its recorded command
line confirms the two-active-processor cap. One unrelated shell-output capture
failed because the host `/tmp` was full, and the Java version probe warned about
its shared-memory file. Named worktree logs were intact and read directly; no
other owner's temporary files were removed. Verifier and server launches used
`TMPDIR=/var/tmp`, and the Apalache launcher supplied a Java temporary directory
there. All earlier evidence was preserved unchanged.

Both owned Java servers (PIDs3966515 and3973810) were terminated with TERM after
their bounded requests; both server jobs exited143. The final process/port check
confirmed both PIDs absent, no owned monitor client, and no listener on8922.
`retention-monitor-server-{1,2}-stop.log` retain the identity and cleanup evidence.
No background job remained. No new long prover run was started after the two
closure timeouts.

All tracked baseline files remained unchanged, including `retention.qnt`, the
three prior combined generators, original reports, package files and manifests.
The frozen model hash remains
`ee3a5f1340e8833a28662fc1596150cef2f2c892411554fe1a8add4d9106018c`.
`results/retention-monitor-sha256.txt` pins the new wrapper/report/evidence and
its frozen imports; the earlier manifests are not rewritten. Server diagnostics
are retained in the two named `retention-monitor*-diagnostics` directories. The
small server handled base, negative control and closure sequentially; its saved
`violation*`/`MCviolation*` files belong to the **deliberately broken initializer
control**, not to the subsequent incomplete arbitrary-Inv closure query.
