# Flat verifier front end for the named-roster v5 format

The node’s [v5 roster format](../../../../engine/compact/src/lib.rs) puts
the 48-byte BLINCS key, 8-byte little-endian stake and 32-byte finalizer
name in each 88-byte row. Distinct roster seats must have distinct names.
They may have the same BLINCS key. A verifier still needs the trusted
chain context and must verify the compact proof body.

| Obligation | Lean declaration |
| --- | --- |
| The duplicate check compares exactly the 32 name bytes | [`NamedRoster.same_finalizer_iff`](NamedAdmission.lean) |
| Admission succeeds exactly for the specified positive stakes, distinct names, strict quorum and well-sized prefix. It returns the roster, hints and untouched proof suffix. | [`RustPilot.prefix_len_spec`, `RustPilot.admit_spec`](admission.patch), [`NamedRoster.admit`](NamedAdmission.lean) |
| The extracted 88-byte leaf and ordered 64-byte node match the independent BLAKE3 implementation | [`NamedRoster.Hash.leaf`, `NamedRoster.Hash.node`](NamedRosterHash.lean) |
| Every representable roster byte slice produces the specified padded tree digest, with the invalid-input result specified as zero | [`NamedRoster.Tree.standard_root`](NamedRosterTree.lean) |
| The portable driver checks framing, profile and trusted caller fields, then gives the backend the specified BLAKE3 seed over the statement, roster and hints | [`NamedRoster.Driver.seed_checked`, `verify_checked`, `verify_for_checked`](NamedDriver.lean) |
| The native decoder reads all seven fields and enumerates marked seats in bitmap order | [`NamedRoster.Decode.statement`, `marked_order`](NamedDecode.lean) |
| The native vector reader returns the specified ordered keys, names, digests and messages, or the specified parsing error | [`Compact.Portable.PathVector.read`](paths.patch), [`NamedRoster.PathInput.agrees`](NamedPathInput.lean) |
| Each decoded name belongs to its selected seat, and equality of full decoded names agrees with the admission duplicate check | [`NamedRoster.PathInput.names`, `same_name_iff`](NamedPathInput.lean) |
| Every admitted roster and hint slice feeds the reader successfully and returns paths in the specified order | [`NamedRoster.PathInput.from_admission`](NamedPathInput.lean) |
| The two-pass controller retains exactly the supplied proof suffix and compares both passes’ outputs, given correspondence of its callbacks | [`NamedRoster.Tape.agrees`](NamedTape.lean) |
| The caller-pinned portable entry agrees on every representable input when the concrete callbacks agree | [`NamedRoster.Tape.verify_for`](NamedTape.lean) |

Charon reads the unmodified Rust source. Aeneas regenerates the models for
the [portable driver](RustRoster.lean), [statement decoder](RustDecode.lean),
[signer path reader](RustPaths.lean) and [two-pass controller](../RustBinding.lean).
The proof project reuses existing header, quorum, BLAKE3 and path lemmas
over the new extraction.

The driver theorem takes an explicit [`BackendAgrees`](NamedDriver.lean)
premise for the transcript reader and equation checker. The two-pass theorem
reduces it to [`Correspondence`](NamedTape.lean) for the native callbacks.
That correspondence, including challenge derivation, proof Merkle
authentication, query positions and arithmetic, remains open. The per-vote
trace must also pick up the extracted finalizer words at its message-hash
call. The pinned Aeneas translator currently fails at the FORS loop in that
signer worker. An isolated borrow scope let the worker translate in a scratch
copy. Correspondence for the production signer worker remains open.

## Replay

Run `bash check.sh /absolute/new/stock-directory` after installing the
[pinned Rust and Lean dependencies](../../../rust/README.md) used by the
v5 verification workspace. `ROSTER_TOOL_HOME` may point to a shared
installation. The script compares the regenerated model with the tracked
one, builds with stock Lean, audits the declarations and rechecks the
entire audit import closure using `leanchecker --fresh`. A development run
can use `bash check.sh --leap /absolute/new/leap-directory` with `leap` on
the path or `LEAP_TOOL` set to the Leap executable. Use fresh project
directories for both runs.
