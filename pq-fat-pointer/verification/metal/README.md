# M7 · One BLAKE3 dispatch

**Flat proving only. Recursion excluded. Human review pending.** The Apple prover uses the Metal `chain` kernel to hash whole leaves and pairs of child digests. This pilot covers a fixed model of that kernel and the numeric arguments selected by two Rust call sites. The [M7 plan](../METAL.md) tracks the full implementation claim and the other eight kernels.

The [recovery checks](dst/README.md#checked-recovery) cover an additional
model of failed commands, allocation refusal and CPU retry. The CPU recorder
also inserts the production drain loop and checks all eight completion patterns
for three submissions, plus failure of either upload in each submission.

## What the two main statements say

* [`Host.leaves_agree`](declarations.txt#L121-L130) concerns a batch starting at an arbitrary leaf. The host supplies a key or a chaining value after a block-aligned prefix. The translated Rust calculation returns the expected parameters and byte offsets. Each active thread in the model produces the 32 bytes specified by [keyed BLAKE3](../../formal/Blake3Chunk.lean). Its eight stores land in the part of the digest buffer reserved for that leaf.
* [`Host.parents_agree`](declarations.txt#L131-L136) concerns one level with an even number of children. One thread handles two adjacent 32-byte digests. It uses the node key without a prefix and writes the result at the corresponding parent index. The proof covers this single dispatch. The loop selecting levels and swapping buffers remains open.

The statements quantify over the inputs satisfying their assumptions. They use Aeneas’s result specifications, which require normal return. The input is a byte list representing the contents of the input buffer. The output is a value and a set of destination addresses. The model never reads a command buffer back from an Apple device.

## Audit queue

**Resume human review at M7-01.** The BLAKE3 `chain` shader source and semantics were explained. Approval is still pending for M7-01 through M7-07. They are separate from the [58 original verifier questions](../register/README.md). The [review script](MetalAudit.lean) prints the exact statements and checks transitive axioms. Read the [run record](replay.txt) for the input digests and tool versions.

| Review | Stock Lean statements | What a reviewer should check | Human review |
| --- | --- | --- | --- |
| <a id="m7-01"></a>[M7-01](#m7-01) · Shader text | [Source and text equality](declarations.txt#L9-L10) | Does the [fixed printer](MetalSource.lean) describe the [production source](../../engine/metal/src/blake3.metal)? Are the same [instructions and table entries](MetalProgram.lean) interpreted in order? | Pending · Resume here |
| <a id="m7-02"></a>[M7-02](#m7-02) · Compression | [Mix, round, schedule and compression](declarations.txt#L11-L16) | Check the four distinct indices, 32-bit addition, left and right rotations, seven rows of the schedule, zero counter and the final XORs against the [reference](../../formal/Blake3Chunk.lean#L36-L85). | Pending |
| <a id="m7-03"></a>[M7-03](#m7-03) · Keyed hashing | [Row, prefix and parent](declarations.txt#L17-L28) | Does the [block loop](MetalChain.lean) use the correct first and last flags? Does resuming from an intermediate value give the complete keyed message with the right prefix? | Pending |
| <a id="m7-04"></a>[M7-04](#m7-04) · Indices | [Grid, bounds, unique writers and coverage](declarations.txt#L29-L62) | Do [these expressions](MetalGrid.lean) match the width and order of the Metal pointer arithmetic? Are all inactive threads excluded? Are all live output words covered exactly once? | Pending |
| <a id="m7-05"></a>[M7-05](#m7-05) · Interface | [Host definitions](declarations.txt#L63-L93) | Do the command, [input view, thread result](MetalHost.lean#L93-L127) and [store intervals](MetalHost.lean#L153-L169) express the intended contract? | Pending |
| <a id="m7-06"></a>[M7-06](#m7-06) · Extraction | [Host arguments and execution](declarations.txt#L94-L120) | Compare the [projection](launch.rs) and [translated functions](Launch.lean) with the [original dispatch](../../engine/metal/src/lib.rs#L214-L256), [leaves](../../engine/metal/src/lib.rs#L325-L337) and [parent call](../../engine/metal/src/lib.rs#L369-L377). Check every cast and division. | Pending |
| <a id="m7-07"></a>[M7-07](#m7-07) · Composition | [Leaf and parent results](declarations.txt#L121-L136) | Are the size, placement, prefix and key hypotheses sufficient? Which caller must supply each one? What guarantees the values are actually written before use? | Pending |

## What connects the source to Lean

The kernel checks equality between the lines emitted for this program and the lines read from the pinned shader, including the final newline. A separate byte comparison checks the reconstructed text. [Compression](MetalCompression.lean) interprets each in-place update from the same program table the printer uses. The mathematical interpretation of the fixed control flow, byte layout and Metal operations is a human review boundary. No general Metal parser, language semantics or compiler correctness theorem is assumed to have been proved.

[`project.py`](project.py) reads the pinned Rust file and regenerates [`launch.rs`](launch.rs) using the numeric expressions from both calls and the dispatch code. It represents buffers by handles and replaces the foreign calls with a record of their arguments. Charon extracts that Rust projection. Aeneas translates it into [`Launch.lean`](Launch.lean). The checker compares both generated files and the [extraction record](projection.json) byte for byte. This leaves the projection itself, the extraction tools and correspondence to the macOS binary as explicit assumptions. Extraction runs on x86-64 Linux with a 64-bit pointer width. The numeric code uses no architecture-specific operations.

### Conditions on the caller

* Use a nonempty dispatch with one through eight full blocks per row. A prefix and a row together fit one BLAKE3 chunk. The prefix has a whole number of blocks, and the supplied chaining value is exactly the result after those blocks. The start bit is set precisely for an empty prefix.
* The rows of this dispatch use at most `2^32` 32-bit words relative to the bound offset. This suffices for the shader’s 32-bit base indices. The input view and output capacity fit all requested rows. The leaf placement fits Rust `usize`.
* Supply the intended input, output and key buffers, little-endian words, valid alignment, live storage and nonoverlapping input and output regions. Each active thread executes once. These are platform and caller obligations. The no-conflict theorem covers the abstract write indices within one dispatch.

**Open.** Prove those conditions at all actual call sites, including zero-sized requests if supported. Cover buffer registration and copies, aliasing and lifetimes, synchronization across dispatches, completion and error handling, the full tree, its transcript and fallback. Keep the Metal compiler, device, driver and framework assumptions visible. The other kernels have their own obligations. This work establishes no general soundness or extraction bound for the proof system.

## Agreement tests

The [Lean runner](MetalCases.lean) executes the translated numeric code, the thread model and the reference computation. The [Rust runner](cases.rs) executes the projected code and uses `blake3` 1.8.9 to compare the full keyed hash with the block API after the prefix. The 100 possible whole-block prefix and row size combinations each have three sample rows. A separate parent call adds three results. The checker compares all 303 rows, including the chaining value, offsets, parameters, grid size and digest. It also checks an inactive thread for each command.

The [recorder](trace.rs) exercises the actual Rust dispatch and leaf helper bodies plus the parent call with stand-ins for Metal. [The build script for the test](cases.sh) inserts those snippets from the pinned host file. It checks the four slots, offsets, upload lengths, grid and group dimensions, encoding order and commit for five reported widths per command. It checks the local layout of `Params`. It never dereferences the upload pointers. All 505 traces are CPU tests. None exercise a GPU or the production fallback.

## Reproduction

Start in `pq-fat-pointer` on x86-64 Linux. Use the [roster extraction toolchain](../rust/README.md) and its pinned Lean dependencies. Fetch the locked `engine/metal` dependencies once if the local Cargo cache lacks them.

```bash
work=$(mktemp -d)
bash verification/metal/check.sh "$work/official"
```

The [official check](check.sh) uses a new project, the stock compiler and `leanchecker --fresh` over the import closure. Only third-party Lean dependencies can be reused. It also reruns extraction and both CPU comparisons. It fails if any [local source](source.sha256), [external input](inputs.sha256), elaborated declaration report or tested row changes.

For development, with Leap 4.35-0.10 on the executable path, run `bash verification/metal/kernel.sh "$work/dev" leap`. Always finish with a fresh official run in a different directory. The official check has no dependence on a Leap conversion or cache.
