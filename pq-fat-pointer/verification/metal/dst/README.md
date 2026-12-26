# M7 · Deterministic simulation of the Metal host

**A model, run on a CPU. No shader, driver or device is exercised, and no production file is changed.** `dst` transcribes the host side of the nine kernels' dispatches (which buffers each command reads and writes, what is waited on, what is checked, what falls back) and explores schedules and failures from a seed. It reports where the host **as written** breaks an invariant, shrinks each failing schedule and replays it. Source lines are at `dev` `e4003a047`.

## Checked recovery

Run `bash check-recovery.sh /tmp/metal-recovery-new` with a new directory. The
historical default (`as-written`) reproduces the original findings at e4003a047.
Use `--recover` for the revised host policy. [Results](recovery.tsv) cover
100,000 seeds for each of six paths. No invariant failed in 600,000 schedules.
The outcome column describes the overall path and may include a mixture of CPU
and GPU stages. Failure injection rates have no predictive meaning for devices.

* The host checks nullable buffer results before constructing owning Rust
  objects. Shared buffers require a usable contents pointer. Registration
  failures leave the CPU path available.
* The tree drains every submitted leaf command, accumulates all failures, and
  checks parent levels before using them. The model uses a serial queue wait
  plus a scan of all statuses. Failure rebuilds the tree from the kept codeword.
* The NTT refill reads the original message, including after partial in-place
  writes. A declined transpose is redone on CPU. Sumcheck checks each command
  before submitting its consumer. A failed prefix is rebuilt from the trace
  after both workers have joined. Dense rows are rebuilt in full.

[Recovery.lean](Recovery.lean) proves that the failure scan accepts exactly
when allocation and every completion succeeded. For any number of dependent
stages, successful outputs agree with CPU evaluation provided each valid
stage does. Retrying from a restored original also agrees, independently of
the damaged buffer. This assumes restoration, trustworthy status reports and
correct successful kernels. The model abstracts away lifetimes and timing.
Correspondence to the Rust implementation, Objective-C ABI and driver remains
open for review. The simulator and CPU dispatch tests provide separate evidence.

## Original findings at e4003a047

Under the model, with failures injected, 1,800,000 schedules gave ([results.txt](results.txt)):

| Host model | I1 | I2 | I3 | I4 | I5 | I6 |
| --- | --- | --- | --- | --- | --- | --- |
| As written | none | none | **every path** | none | none | **every path** |
| `--assume-status-checked` (hypothetical: failures reported as `None`) | none | none | none | **`ntt`, `flat`** | none | none |
| `--failure-is-error` (hypothetical: failures are errors) | none | none | none | none | none | none |

1. **I3, as written: a failed command's output is consumed as valid.** No host function reads a command buffer's status. `encode_in_place` and `transpose_lane_major` commit, wait and return `Some(())` (`engine/metal/src/ntt.rs:111-120`, `166-171`), `dense_rows` likewise (`engine/metal/src/sumcheck.rs:165-170`), `first_rounds` waits on the last of three command buffers and copies the sums out (`sumcheck.rs:318-330`), and `Tree::levels` waits and reads the digests (`engine/metal/src/lib.rs:345-347`, `362-375`). If the GPU faults or runs out of memory, the caller is told the GPU path succeeded. Shrunk schedules: [tree](counterexamples/tree-as-written-I3.txt), [ntt](counterexamples/ntt-as-written-I3.txt), [transpose](counterexamples/transpose-as-written-I3.txt), [first_rounds](counterexamples/first_rounds-as-written-I3.txt), [dense](counterexamples/dense-as-written-I3.txt), [flat](counterexamples/flat-as-written-I3.txt).
2. **I6, as written: buffer allocations are unchecked.** metal-rs returns the object from `newBufferWithLength:` without a nil check (`metal` 0.33 `device.rs:1934-1939`), and no caller checks either: `Tree::new` (`lib.rs:278-283`), `SharedBuffer::zeroed`, which also registers `contents()` of the buffer (`sumcheck.rs:62-71`), the scratch and output buffers of `first_rounds` and `dense_rows` (`sumcheck.rs:140-147`, `245-274`), the parameter buffers in `ntt.rs`. A failed allocation is then bound to encoders, and for `out`, the level digests and the gate storage its `contents()` pointer is read or written by the CPU. Messaging nil is a no-op in Objective-C and `contents()` of nil is a null pointer, so this is a null dereference, not a quiet wrong answer; the model reports it as required output never written. Shrunk schedules: the six `*-as-written-I6.txt` files.
3. **I4, hypothetical: checking the status and returning `None` is not enough for the NTT.** `encode_whole_on_gpu` answers a `None` from `encode_in_place` by running the in-place CPU transform from block 0 (leanVM `pcs/src/ntt/encode.rs`, added by `engine/the former GPU Merkle patch`). The passes run in place over the whole codeword, block 0 included, so after a failed command block 0 is no longer the message. A corrected host must refill block 0 before falling back, or treat the failure as an error. [ntt](counterexamples/ntt-assume-status-checked-I4.txt), [flat](counterexamples/flat-assume-status-checked-I4.txt). The other fallbacks are safe in this respect: the CPU transpose rewrites block 0 from the message, and the CPU row builder rebuilds every row from the trace.
4. **A recoverable failure that aborts.** If the sumcheck pipelines fail to build after `first_rounds_available` said yes (it checks the device and the two registrations, not the pipelines: `sumcheck.rs:174-181`), `first_rounds` returns `None` and the caller panics (`native-blake3/src/sumcheck.rs:1384`). No invariant is broken, since nothing wrong is consumed, but the proof is lost where the CPU could have done the planes. Counted in the `abort` column.

**Which layer contains findings 1 and 2 in practice.** `prove_with` verifies every flat proof before returning it (`engine/src/flat/mod.rs:424`, `verify_at`). A codeword, tree, plane sum or dense row computed from a failed command gives a transcript that does not correspond to the committed data, so that check refuses the proof and the process reports an error: this is how the kernel's missing tail sums surfaced on 21 December (`engine/GPU.md`). The `self-verify-would-refuse` column counts those runs, under the modeled assumption that a proof built from wrong intermediate data does not verify; that is a soundness property of the proof system, not something this simulator establishes. So the observable effect is a refused proof or a crash, not an accepted wrong proof. The invariant is still broken at the host boundary: the GPU functions report success over output they never obtained, no CPU fallback runs, and callers outside the flat prover that use these functions without a following verification would have no protection. None was found on this revision.

I1, I2 and I5 held on every schedule in all three models: no consumer reads before the command it depends on completes, CPU and GPU writers never overlap (the planes are split by `split_at_mut` at `native-blake3/src/sumcheck.rs:1359`, and leaves are dispatched only for finished blocks), and every registration is released before its memory is freed. These hold **given the modeled Metal guarantees below**; they are not established for the real queue.

## What is modeled, and what is assumed

| Real | Model |
| --- | --- |
| Memory: `pcs::Words`, `SharedBuffer`, Metal buffers | Regions of a few cells, each cell uninitialized, CPU-written, pending under a command, GPU-written, or unknown after a failure. Freed bases can be handed out again. |
| The registry, `lib.rs:179-212` | A map from base address to region, `locate` as the greatest base at or below the slice. |
| Command buffers and encoders | Ordered encoders with read and write sets of cell ranges. The write sets are the coverage facts proved in [`../ntt/`](../ntt/README.md): `NttGrid.word_inj`, `word_surj` (a pass touches every word once), `NttCompose.blit_ranges`, `plan_layers` and `run_eq` (layers `start..log_d` once each, checked per run as I6), `NttTranspose.out_cover`, `SumcheckIndex.dense_inj`, `dense_surj`. |
| Host control flow | `src/host.rs`, one function per real function, each step citing its lines. |
| CPU threads beside the GPU | Background actors (the CPU's planes in the scope at `sumcheck.rs:1365-1378`, the CPU encode streaming blocks to the hasher) interleaved by the seeded scheduler. |

Assumed about Metal, and labeled as assumptions wherever they are used:

* **Serial queue.** Command buffers of one queue complete in commit order, encoders in encoding order. `Tree::levels` and `first_rounds` rely on this when they wait only on the last command.
* **Failure.** A failed command leaves every range in its write sets with unknown contents; later commands still run. Which encoders of a failed command ran is not assumed.
* **Shared memory.** CPU writes made before a commit are visible to that command, and its writes are visible to the CPU after completion.

Not modeled: what any shader computes, the compiler and driver, real timing, the pipeline cache, memory pressure, device loss in mid-queue beyond a failed command, the leanVM CPU encode beyond its writes, the merge prover, and the hosts' unchecked size casts recorded in [`../ntt/README.md`](../ntt/README.md). Failure rates are the simulator's (one command in 16, one allocation or setup in 24), chosen to reach failures quickly; they say nothing about how often hardware fails.

## Invariants

* **I1** No consumer (CPU code or a later dispatch) reads a range whose last writer has not completed, or that was never written.
* **I2** No CPU write overlaps the read or write set of a command in flight.
* **I3** No output of a failed command is consumed as valid.
* **I4** A fallback reads only inputs still as the CPU wrote them.
* **I5** No registered region is freed, no region is freed with a command in flight on it, and `locate` never returns a stale registration, including after address reuse.
* **I6** A reported success leaves the required output fully written: NTT layers `start..log_d` each ran once, and no invalid buffer was bound, read or written.

## Reproduce

Standard library only; the same commands on Linux and macOS. Run here on macOS arm64 with rustc 1.100.1. **Not run on Linux in this session.**

```sh
cd pq-fat-pointer/verification/metal/dst
cargo test --release
cargo run --release -- --seeds 0..100000 --out counterexamples
cargo run --release -- --seeds 0..100000 --assume-status-checked --out counterexamples
cargo run --release -- --seeds 0..100000 --failure-is-error
cargo run --release -- --replay counterexamples/ntt-as-written-I3.txt
cargo run --release -- --seed 7 --steps 64 --path flat
```

`--path` is `tree`, `ntt`, `transpose`, `first_rounds`, `dense`, `flat` or `all`. A replay prints the schedule's trace and exits 1 when it reproduces the recorded invariant, 2 when it does not. Choice 0 is always the benign default, so a shrunk schedule lists only the events that matter: in [`tree-as-written-I3.txt`](counterexamples/tree-as-written-I3.txt) the single `1` is the first leaf command failing. The generator is splitmix64 and every collection is ordered, so runs are identical across platforms; the tests check that a seed and its recorded choices give the same trace.

The two corrected models describe code that does not exist. They are there to show which invariants a fix would restore, and that the obvious fix needs care for the in-place NTT.
