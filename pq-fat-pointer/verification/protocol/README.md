# M3 · A proposed flat BLINCS-128 protocol

**Protocol adoption pending. Flat proofs only. Recursion is excluded.** The M2 design was accepted on 2026-12-20. Its [58 human review questions](../register/README.md) remain pending. This packet proposes a mathematical protocol for review. It changes no deployed proof bytes, implementation or verification policy.

**All nine requirements agreed, 2026-12-21.** The [design record](REVIEW.md) distinguishes each requirement from the evidence and open proofs. The candidate uses a 12-byte envelope and binds the caller-pinned version, signature suite and security profile into Fiat–Shamir. It requires fresh v4 certificates. Resolve the completeness and extraction questions below before proceeding to the independent verifier at M4. Return protocol changes for review.

Start with [the nine review questions](REVIEW.md), the [elaborated theorems](declarations.txt) and the [Lean source](FlatProtocol.lean). The candidate instantiates [the same M2 contract](../../formal/FlatContract.lean#L63-L89) for both future implementations. The formal decision takes a statement and certificate. Only the mathematical prover receives signatures.

**M3-07 decision, 2026-12-21.** Retain 17-bit grinding. The project owner deferred the direct sampling prototype proposed in the [feasibility study](feasibility/README.md) to extremely low priority. Perfect completeness remains required. The [sampling theorem](feasibility/FlatFeasibility.lean#L173-L180) identifies exactly when the step fails. We still need to prove that a passing nonce exists at every reachable honest search.

**M3-08 study, 2026-12-21.** Keep strict extraction. [The relay study](relay/README.md) distinguishes a visible proving request from a proof that was already public. Lean proves how to reuse an opening from a validated, visible request. For the public-only relay, one permitted program must be able to produce a valid opening using the public bytes alone. The [verifier replay study](public-access/README.md) shows that access to an accurate verifier log can be replaced by one read of the public pair and local computation, with explicit costs. The [proving request study](issuance/README.md) proves when this experiment can use earlier validated inputs, even across different bitmaps. Its recorder fails on a pre-existing certificate without such inputs. An efficient general extractor remains open.

## Two issues to settle before adoption

1. **Perfect completeness.** [Honest.nonce](FlatProtocol.lean#L945-L965) selects the first 64-bit nonce satisfying a 17-bit check for each WHIR level. It returns failure if there is none. The existing Rust generator assumes a hit. [nonce_failure and nonce_least](FlatProtocol.lean#L1371-L1378) characterise the finite search. [nonce_roundtrip](FlatProtocol.lean#L1407-L1419) proves the next challenge agrees when the search succeeds. At 1,024 signers there are five levels. Success on all tested inputs gives no universal existence theorem. Require a proof of existence for every reachable honest state or a separately reviewed, total protocol design with its own security argument. Keep the zero-error requirement. [candidate_perfect_iff](FlatProtocol.lean#L1154-L1162) makes that gap visible. It proves an equivalence, leaving the right side open.
2. **Strict knowledge, including copies.** A forwarded certificate can arrive without the original signing data. The extractor's allowed access to earlier proving calls, their witnesses, prior certificates and auxiliary information needs precise semantics in each model. Require a justified extractor for the full approved experiment, including prior proofs supplied as advice. The current argument supplies none. Treat this as a feasibility gate for the entire succinct design. The issued-only exception remains unapproved.

The statement comes from the caller. The chain supplies the authoritative roster commitment and size for the vote. Selection rules on chain, signer intent, key compromise and consensus outcomes remain outside the proof. The aggregator can choose the final bitmap. The [accepted requirements](../profiles/SUITES.md) cover both classical adversaries and quantum adversaries with coherent access to public hashes. The long-term 160-bit target is a planning goal. No numerical security claim or migration to SLINCS-160 is included here.

## Review example · A relay without signatures

Alice aggregates 1,024 signatures. Bob receives the public statement and the resulting certificate and forwards both unchanged. Bob and the recipient need no signatures. Under the approved strict requirement, the security argument must still account for a valid roster and a signature for every marked position.

| When the proof was created | What the argument needs to establish |
| --- | --- |
| During the experiment | Specify what the extractor may observe at issuance. Justify any extraction at that time and charge for the work and any retained state used for a later copy. |
| Before the experiment | Bob may start with a public certificate. Explain how the guarantee holds with the information actually available. A record of the public bytes supplies no private witness. |

[The relay study](relay/README.md) extends [the earlier implications](feasibility/README.md#m3-08--what-if-a-relay-only-has-the-certificate). It includes an exact-copy rule, a bound across correlated submissions and a separate test for prior public inputs. The record of a public proof alone supplies no signatures. In each of the classical and quantum models, the same extractor for Bob’s program must cover both cases within its specified budget. Any change to these requirements needs review before M4.

**What if Bob records the verifier?** Lean proves that a recording of the specified verifier events supplies no extra information. Recomputing them can still cost time and memory. [Rust and Lean agreed on 5,526 events](public-access/events.tsv) from eight public pairs, including two full votes. Each full proof yielded 814 events. The test never supplied the original signed batches to either adapter. The [formal results and assumptions](public-access/README.md) distinguish recomputing a verifier transcript from observing an earlier proving call.

## Decision on the components

| Component | Proposal | Reason and remaining cost |
| --- | --- | --- |
| Application and signatures | Keep the M2 relation and exact BLINCS-128 signature plan | Preserves the public statement and disclosed-witness theorems. The compact wiring still needs a proof of equivalence to the ordered calls. |
| Certificate transport | Accept a 12-byte envelope with a single pinned configuration | The caller checks the version, suite and profile. These identifiers also enter the initial transcript. Unframed proofs are outside the new language. |
| Hashes and reductions | Keep keyed BLAKE3, the binary fields, direct compression constraints, GKR and packing | Reuses the measured engine. Replacing these would also replace the arithmetic, encoding, and correspondence work. Each reduction needs a completeness and security argument. |
| Commitment and transcript | Keep the WHIR arithmetic with log inverse rate 1 and use the v4 domain | The v3 timings provide a baseline. The nonce obligation is unresolved. Any replacement needs a total generation rule, new bounds, separate classical and quantum arguments and a fresh benchmark. |
| Alternative with full disclosure | Keep as the M2 application oracle only | The 1,024 signatures alone occupy 6,815,744 bytes. This exceeds the 1 MiB certificate cap before adding the roster. |
| Implementations | Defer the independent verifier and changes to portable Rust until review | The mathematical model uses exhaustive finite sums. Its definitions supply a target for two independent refinements. |

## Exact wire proposal

All integers are little endian. Offsets are zero-based. The 238-byte [statement](../../formal/FlatStatement.lean) is separate. Pin the configuration before examining the certificate. Check the proof size from its buffer length before reading either buffer. The cap of 1,048,576 bytes includes the header. The abstract predicate specifies which requests are accepted. The [early rejection requirement](../../formal/FlatRefinement.lean) also constrains execution order, work and scratch space.

| Bytes | Meaning |
| --- | --- |
| 0–2 | ASCII `CFP` |
| 3 | Envelope version 4 |
| 4 | Suite 1, BLINCS-128 |
| 5 | Profile 1, log inverse rate 1 |
| 6–7 | Both zero |
| 8–11 | Exact number of remaining bytes, u32 |
| 12 onward | Fresh v4 profile-1 payload, as described below |

The sole [configuration](FlatProtocol.lean#L18-L48) uses version 4, suite 1 and profile 1. It maps to the M2 configuration with version 4, profile 1 and parameter bytes `01 01 00 00`. Each identifier names fixed semantics. Reject other values, including a nonzero reserved byte. The caller decides which configuration is enabled before reading the certificate.

### Fiat–Shamir binding

Use `H(name, data)` for standard keyed BLAKE3 with the public UTF-8 key `Crosslink/v3/` followed by the name and padded on the right with zeroes to 32 bytes. Keep these primitive key names fixed. The protocol version enters the [domain input](FlatProtocol.lean#L197-L217) through the exact eight-byte tag shared with the frame. In the following, `||` concatenates bytes and quoted text is UTF-8 without a terminator.

```text
tag    = 43 46 50 04 01 01 00 00    (hex)
domain = H("domain", "Crosslink flat WHIR BLAKE3" || tag)
input  = H("flat/input", statement || roster || hints)
chain  = H("FS/init", domain || input)
```

The expected domain digest is `7da12434d33c034532b0557f9c8ac9bfacea307fb61d315848c2443f26bd8084`. The initial chain precedes the first commitment. Both parties use the pinned tag. Its bytes must equal the received header prefix. The four length bytes follow from the finished authentication paths and are checked by the parser. Including them in the initial seed would make the seed depend on the queries that it determines.

[accepted_profile](FlatProtocol.lean#L1166-L1191) connects the received tag, the caller configuration and the exact replay that passed the equations. Distinct configurations in this registry have distinct inputs to the domain hash. The theorem makes no claim of hash injectivity. Reusing the old payload with a new header fails the conformance tests. No legacy fallback is specified.

### Statement and payload

The caller supplies the expected vote and obtains the ordered roster length and commitment from the trusted chain. The aggregator can select the signer bitmap. [Delivered](FlatProtocol.lean#L1193-L1220) composes the caller's checks with acceptance of those exact statement bytes. It implies that the payload prefix has a unique admissible roster with that commitment. This uniqueness concerns the literal prefix. Binding an external commitment to its intended preimage remains a cryptographic obligation.

Let `n` be the roster size and `k` the number of selected positions.

1. Read `52n` bytes in roster order, each a 48-byte key and u32 stake. Check header eligibility, the commitment, distinct keys and the strict quorum `3 × signed stake > 2 × total stake` under the M2 predicates.
2. Read `80k` hint bytes in increasing selected-position order. For each signer use 32 output bytes from compression call 3 and 16 each from calls 200, 318 and 436. The verifier enforces these through wiring. The remaining bytes encode the transcript and authenticated rows.
3. [Derive the shape](FlatProtocol.lean#L106-L153) from `k`. Derive the [initial state](FlatProtocol.lean#L157-L237) from the v4 domain and keyed digest of the statement, roster and hints. Use the specified BLAKE3 tree split, keyed flags, two output halves, slot tags, padding and challenge projection. Each field element uses three u64 limbs. A root occupies 32 bytes and absorbs as two padded halves.
4. Follow [schedule](FlatProtocol.lean#L347-L400) in order. Read roots, scalars and nonces from the front. Read each Merkle row or sibling from the back, preserving byte order inside each token. Derive every query from the transcript. Check authentication paths in ascending distinct index order, then restore repetitions and original order for the arithmetic. Require both cursors and the pending sample to be exhausted.
5. Apply [equations](FlatProtocol.lean#L603-L614) to the exact event sequence, consuming all of it. Require the [same canonical statement, envelope and profile](FlatProtocol.lean#L829-L876). Parsing a frame or authenticating paths alone never suffices.

## Mathematical generation and checking

[Honest.emit](FlatProtocol.lean#L915-L1152) uses finite sums over Boolean cubes and interpolation. This is a mathematical definition with impractical evaluation cost. It does not call the acceptance predicate. The [acceptance independence theorem](FlatProtocol.lean#L878-L879) shows that changing the emitter cannot change which inputs pass.

* Expand 561 ordered calls per selected signature. Put the 36 I/O words and 336 carry words in a zero-padded 256-word row of 64-bit words, with the original words packed in pairs. Pack three 64-word strips across groups. Commit the stack and send its out-of-domain evaluation.
* Work in the binary polynomial basis with `X^64 + X^4 + X^3 + X + 1`, then `Y^3 + Y + 1`. Use XOR for addition. [Honest.reduce](FlatProtocol.lean#L969-L991) interpolates each quadratic at 0, 1 and X. In the initial call reduction the prover sends all three coefficients. The verifier checks the equality-weighted relation. Other rounds send the constant and quadratic coefficients and reconstruct the linear coefficient from the running claim.
* Reduce the 11,008 compression gates and then their linear wiring. The verifier [evaluates the linear map](FlatProtocol.lean#L617-L687) on a weighted row, including the active-call scaling of its constant. Reduce the strip coordinates and the separate [public BLINCS wiring](FlatProtocol.lean#L689-L808). The latter folds high coordinates first. Check all copy and literal contributions, and reject repeated destinations.
* Use [ring switching](FlatProtocol.lean#L525-L535) and batch the stack claims with the initial out-of-domain claim. Commit each successive folded table in [the prescribed basis](FlatProtocol.lean#L537-L601). Authenticate all queried rows. Check the final rows against the residual polynomial and the last sumcheck claim against the accumulated weights. The generator sends openings in reverse token order. [Honest.opening](FlatProtocol.lean#L1105-L1130) spells out the folds, additional claims and terminal messages.
* At 1,024 signers the shape has 574,464 calls, 9 groups, 54 populated lanes and 27 variables. The five query counts are 225, 56, 32, 23 and 18. The computed maximum size estimate over every `k` from 1 to 1,024 at the maximal roster size is **533,116 bytes**. It charges a separate path for every query. The [feasibility study](feasibility/README.md) proves the maximum of this formula in Lean. A theorem connecting it to all encoder outputs remains open.

See [evidence and reproduction](EVIDENCE.md). No compact-proof security theorem, independent M4 verifier, full Charon/Aeneas extraction or accelerated-path equivalence is claimed.
