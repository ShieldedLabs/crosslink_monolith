# Reading the existing flat engine

**Flat only. Recursion excluded.** This guide follows the measured Rust v3 implementation. M2 specifies application meaning and the goals of a future protocol. Review of those goals gives no assurance about the compact proof code below.

## Which bytes go where?

| Boundary | Where to start | What to inspect |
| --- | --- | --- |
| Caller and CLI | [main](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/src/main.rs#L141) | The caller supplies the approved public input and rate. The CLI reads files, decodes the batch or statement with fixed-width bincode and rejects trailing bytes in that object. The proof file is a separate byte vector. The CLI defaults to rate 1 and also accepts 2–4. Only rate 1 is in the measured profile here. |
| Library | [prove_at](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/src/flat/mod.rs#L230), [prove_with](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/src/flat/mod.rs#L236), [verify_at](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/src/flat/mod.rs#L527) | These take typed inputs. Proving takes a batch. Verification takes a statement, proof slice and rate. Reusing a workspace in `prove-many` still produces individual proofs. |
| Vote and roster | [identity](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/statement/src/lib.rs#L107), [check](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/statement/src/lib.rs#L129), [statement](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/statement/src/lib.rs#L165), [leaf_hash](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/statement/src/lib.rs#L145), [quorum](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/statement/src/lib.rs#L86) | Look for the precommit bit, positive height, roster length, unused bitmap bits, duplicate keys, padded tree, nonzero stake and strict threshold. The roster encodes stakes in four bytes but leaf hashing widens each stake to eight bytes. |
| Verifier prefix | [parse](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/src/flat/mod.rs#L112), [domain](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/src/flat/mod.rs#L41) | The library checks a 1 MiB proof limit, reads 52 bytes per roster member and 80 bytes per selected member, reconstructs the roster and checks quorum. The statement and prefix seed the transcript. The version label and rate supply its domain. The CLI has already read the files into memory. |
| Independent pilot | [Rust source](https://github.com/ShieldedLabs/crosslink_monolith/tree/formal/blincs-flat/pq-fat-pointer/verification/rust), [agreement theorem](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#lean/Admission.agree/IMP-01) | This separate reader takes two byte slices. It checks the public structure, key uniqueness, stake, quorum and available prefix length. It returns an offset or rejection. It leaves the root, hint contents, signature validity and every byte of the remaining proof outside the claim. See the released register for exact proof inputs. |

## Producing and checking a compact certificate

| Computation | Where to start | What to inspect |
| --- | --- | --- |
| Generate trace | [prepare](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/src/flat/mod.rs#L176), [signature_calls](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/lean/src/batch.rs#L163), [verify_blincs](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/lean/src/blincs.rs#L54) | The host checks for a signature exactly at selected positions. It traces each selected BLINCS verification, checks the resulting root and call count, and writes hints in signer order. The `lean/src` files here are Rust. |
| Commit and open | [prove_calls](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/src/flat/mod.rs#L340), [prove_stack](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/src/flat/mod.rs#L400), [reduce_strips_at](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/native-blake3/src/engine.rs#L129) | Follow the committed packed witness, reductions, link evaluations and polynomial opening on a common transcript. The prover checks the resulting certificate with `verify_at`. |
| Check hashes | [reduce](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/src/flat/mod.rs#L473), [reduce_stack](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/src/flat/mod.rs#L482), [round](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/native-blake3/src/sumcheck.rs#L37), [verify_scaled](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/src/gkr.rs#L160) | The flat verifier reads reduction coefficients and the gate opening on that transcript. An exhaustive check of a disclosed trace in Lean is a different computation. The relation between the two is open. |
| Check wiring and packing | [verify](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/src/flat/packing.rs#L65), [verify](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/src/flat/links.rs#L187), [evaluate](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/src/flat/wiring.rs#L481), [verify_points](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/src/flat/packing.rs#L249) | Follow the conversion of the gate and link claims to packed evaluations, then the ring switch in `reduce_stack`. |
| Check final opening | [verify_opening](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/src/flat/mod.rs#L532), [hash](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/proof-hash/src/lib.rs#L28), [squeeze](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/proof-hash/src/lib.rs#L192) | Follow the patched WHIR verifier, BLAKE3 hashing and final transcript consumption. Establishing totality, transcript semantics, binding and security in both adversary models remains future work. |

The fixture generator and tests have a separate reference implementation. They use [sign](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/crosslink_zkp_epoch/src/blincs.rs#L381) and [verify](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/crosslink_zkp_epoch/src/blincs.rs#L489) through the `pq-blincs-reference` target. Cargo includes this one file for those comparisons. That target and the Epoch proof backend are outside the measured engine graph.

## Patched leanVM locations

[The setup script](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/setup.sh) starts from leanVM `029b584a0d74aa62dd1868b7aabda2a5ed406f16`. Apply the 13 patches in the order in [the baseline manifest](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/verification/baseline.toml). The register reconstructs and checks Git tree `918cdb2834e25923c0fe09fca7b017ab25697e56`. Read these locations under `engine/upstream` **after** patching.

| Boundary | Location |
| --- | --- |
| Commitment | `crates/prover/lean_vm_core/src/pcs.rs:75 · commit_with_lanes` |
| Prover opening | `crates/prover/lean_vm_core/src/pcs.rs:156 · open_with_lanes` |
| BLAKE3 transcript state | `crates/verifier/src/transcript.rs:29 · new` |
| Proof cursors | `crates/verifier/src/transcript.rs:80 · new` |
| Pair hashing | `crates/verifier/src/merkle.rs:6 · hash_pair` |
| Ring switch | `crates/verifier/src/ring_switch.rs:72 · ring_switch` |
| WHIR verifier | `crates/verifier/src/whir.rs:266 · verify_whir` |
| Consumption check | `crates/verifier/src/transcript.rs:262 · finish` |

## What the dependency record establishes

The [resolved graph](dashboard/engine-dependencies.tsv) contains 51 packages including the root, with 118 direct edges. Eight packages live in this project, 12 in the patched leanVM tree and 31 in the registry. It includes normal and build dependencies and enabled features. A dash marks an empty field. Paths start at `pq-fat-pointer`. Registry checksums come from `engine/Cargo.lock` with SHA-256 `dd3e9757376be58fcbe2a253ba57a530e1e4967411b0ef4db2d5a235e67a8104`.

The measured source is `0c65eb3afa68e4a5d988b298d304e2aee5dbb1cd`. The baseline revision `7cde509bb38f1cc50071a13c9f2fc0ce81f82259` also contains the measurement records. The formal branch adds two separate examples under `statement/examples` for mask fixtures and disclosed witness comparisons. Neither is compiled into the measured engine. The target is `x86_64-unknown-linux-gnu` with Rust 1.99.1, `release-lto`, `target-cpu=native` and default `host-products`. The latter enables `verifier/host-clmul`. Its x86 [product](https://github.com/ShieldedLabs/crosslink_monolith/blob/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer/engine/host-clmul/src/lib.rs#L8) uses a target-specific intrinsic when PCLMULQDQ is enabled. Hardware, dispatch, compiler, allocator and library behavior require separate justification.

A Cargo graph lists dependencies of a build, including shared VM crates such as `keccak256` and `keccak_gkr`. It cannot identify the functions executed for a flat certificate. For the BLAKE3 path inspect the transcript, Merkle and proof hash sources above. No comparison of this graph establishes that a measured binary corresponds to the Lean definitions.

From `pq-fat-pointer/verification` after engine setup and fetching the locked packages, run

```sh
python3 -B -m dashboard.engine
python3 -B -m dashboard.engine --print
```

The first command checks the reconstructed table and source locations. The second prints the table for independent comparison. These checks leave human review of the route and the cryptographic claims open.
