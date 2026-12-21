# M3-08 · What if we replay the verifier?

> **Earlier M3 study.** The owner later approved [`issuedOnly` for M3-08](../issued-only/README.md). The discussion of strict extraction below records the earlier requirement. The 17-bit grinding step remains in place.

**Strict extraction is still open. Flat proofs only. Recursion is excluded.** This study leaves the protocol, grinding, verifier and validator requirements unchanged.

Alice aggregates 1,024 signatures. Bob starts with the resulting statement and proof and forwards them unchanged. Can the security argument gain anything by giving its extractor a recording of the verification?

**An accurate recording of these verifier events gives no extra information.** Lean proves that a program can ask once for the statement and proof, recompute the events locally and reproduce the answer distribution of a program that reads the two sources repeatedly, even adaptively. Recomputing and storing them costs resources. We still need an efficient extractor that produces a valid signed batch. The argument does not prove that doing so is impossible.

Bob and every receiving validator can keep using just the public inputs. Only the [knowledge experiment](../../../formal/FlatGames.lean#L177-L199) has to produce an opening. Any valid opening for the exact statement suffices.

## What the recording contains

| Source | Available to the program | Consequence |
| --- | --- | --- |
| Raw public input | The 238-byte statement and the proposed v4 certificate | The program can read the ordered roster, stakes and proof data. |
| Verifier view | The decoded statement, roster, per-signer hints and ordered events | These come from the same public bytes. A recorded copy can save computation. |
| Issuance history | No original signed input, private proving state or log of earlier proving queries | The [separate rule for an observed proving request](../relay/README.md) requires justified access at issuance. |

The [projection](FlatPublicView.lean#L19-L100) parses the length-bounded frame and recomputes the specified transcript. Events include roots, field values, challenges, nonces and authenticated row openings, in order and with repeated queries retained. Authentication paths are checked during replay. The event list does not repeat the sibling bytes. A faithful recording must match this computation, including when it fails.

[Acceptance](FlatPublicView.lean#L102-L125) is equivalent to obtaining a view that **also** passes eligibility, roster admission, commitment and algebra checks. Parsing alone is insufficient. This reuses the M3 mathematical specification. The independent executable Lean verifier is still a later milestone.

## What Lean proves

1. [Repeated access](FlatAccessMachine.lean#L24-L181). One fixed program has local state and a finite number of moves. Each move can depend on the previous reply, use random choices and charge local work. Timeout counts as failure. For a faithful record, replacing the service with a local computation preserves the **joint** law of the reply, call count and cost. No independence between requests is needed.
2. [Strict knowledge on the relay](FlatAccessProof.lean#L34-L105). With equal setup charges, the experiment with the record and the experiment with the locally computed view satisfy exactly the same strict goal. A single program must work for every allowed input within the adversary budget. Even for the smaller set of honestly issuable pairs, this requires producing a valid opening from public data. The necessity direction does not need completeness.
3. [One external read](FlatSingleRead.lean#L33-L115). The compiled program requests the raw pair once, then runs the old controller locally. It produces the same answers even if the external transcript method is unavailable. It pays for every original action, the new request and the entire chosen setup. Output is charged once. [The budget transfer](FlatSingleRead.lean#L116-L137) specifies the required extra allowance when a faithful stored record was originally free. Nothing enlarges a fixed security budget automatically.
4. [Moving to a larger experiment](FlatSingleRead.lean#L140-L155). A uniform reader on **all** prior pairs of admissible sizes would suffice after an arbitrary public submission if the experiment can actually run it within the complete joint budget. This preserves the public output distribution exactly. Restricting the premise to honestly issuable proofs does not give this conclusion.

## Two checks on any proposed program

**It needs a public input.** [A valid disclosed batch fixes a single statement](FlatAccessCosts.lean#L18-L73). The header fixes the vote, count and bitmap. Decoding the same rows yields the same commitment. This uses no collision assumption and permits multiple batches for a statement.

Suppose the same program has failure probability at most `ε` on each of two different statements. Before its first read, the distribution of its answers is independent of which input the server holds. An early answer that succeeds on one statement must fail on the other. Consequently the probability of **failure or no public request** on either input is [at most `2 × ε`](FlatAccessCosts.lean#L79-L149). This says nothing about how the program uses a response. It applies to the stated interface with no input before the first request.

[Two issued statements suffice](FlatAccessCosts.lean#L204-L233) when the adversary budget covers the copy test and `2 × ε < 1`. [Two different full votes](FlatAccessCosts.lean#L237-L258) also follow conditionally from perfect completeness. That premise remains open. The votes are application examples, with no claim about which votes a chain actually chooses.

**It must do more than copy input bytes.** On a full, accepted 1,024-signer instance the [output size and accounting lemmas](FlatAccessCosts.lean#L151-L200) give the following checks.

| Quantity | Bound in this model |
| --- | ---: |
| Public statement plus capped proof | At most 1,048,814 bytes |
| Header, roster and hints in a full proof | At least 135,180 bytes |
| Valid answer in the disclosed encoding | Exactly 6,886,614 bytes |
| Joint step allowance before boot and setup | At least 6,886,855 plus the actual proof length |

The last row charges the relay one dispatch plus the input length, and a successful program one or more requests plus one dispatch and the output length. The [conditional floor of 7,022,035 steps](FlatAccessCosts.lean#L260-L268) uses only the required header, roster and hints as a lower bound on the proof length. These are abstract byte charges. They say nothing about CPU time, RAM, signature entropy or other encodings. The length comparison excludes outputs no longer than the input. It does not exclude expansion or other computation.

## What to audit

* **SEC-02 and THR-10.** Check the exact [joint experiment](FlatAccessProof.lean#L23-L52), its quantifier order and the required [opening](../relay/FlatRelay.lean#L25-L66). The mathematical predicate that an issuance was possible is never sent to the controller as data. No prior certificate is exempt.
* **SEC-03, SEC-04 and TRUST-02.** The two external methods return classical values. Local transition laws are parameters. For each model justify a real implementation, the allowed state, and charges on every path. Count preprocessing, advice, working storage, queries, gates and retained quantum state. There is no copy of a quantum register or automatic classical record of coherent queries. A probability distribution with a cost label is insufficient to establish a time bound.
* **TRUST-01 and IMP-04.** Review [the elaborated statements](declarations.txt) and [replay record](replay.txt). The official kernel checks the Lean implications. Agreement on examples does not establish Rust correspondence. These are supporting results for the [existing audit register](../../register/README.md). No human review is signed off here.

For comparison, [leanVM's formal experiment](https://github.com/leanEthereum/leanVM/blob/5693a0f899bf77f02e59c567e88c8ac22302555a/formal/Security/LeanVmSoundness.lean#L42-L65) records calls made by the adversary from an empty log and gives that history to its extractor. Replaying a public verifier cannot retroactively observe Alice’s earlier execution. [ArkLib's measured extractor](https://github.com/Verified-zkEVM/ArkLib/blob/08dd9464aa25b80202f3877103676d59f24aa013/ArkLib/Interactive/Security/MeasuredKnowledgeSoundness.lean#L12-L35) separately requires a named program and a bound on every execution path. These examples motivate the distinctions here. Neither supplies a security theorem for this candidate.

## Test evidence

The [Rust adapter](dump.rs) records the events in a [scratch build](record.patch) and writes them only after the verifier completes successfully. The [Lean adapter](ViewCases.lean) evaluates the public projection without any signed batch. [The comparison](public.py) checks the input digests, compares the complete binary views, parses every event and checks the counters. The test encoding tags each event, writes little-endian integers and preserves duplicate queries. Its size is distinct from proof size.

* [Eight pairs](events.tsv) produced 5,526 matching events and 2,661 queried rows. The two full certificates each gave 814 events and 354 rows. The sparse case selected three of 1,024 seats.
* Both adapters rejected all 128 framing changes. Each example changes one bit of each header byte in turn, then truncates or extends each public file by one byte.
* Rust checks the complete proof. This Lean comparison checks the view. A separate signed-batch regression checks application decisions using independent input files.

## Reproduce

Prepare the [pinned Lean packages and Rust dependencies](../README.md) first. From `pq-fat-pointer/verification/protocol/public-access`, use fresh directories. Skip the M3 generation command if the eight pairs are already available.

```bash
work=$(mktemp -d)
bash ../check.sh "$work/fixtures"
bash kernel.sh --leap "$work/dev"
bash check.sh "$work/official" "$work/fixtures"
```

The last command builds from source with stock Lean, disables Lake artifact restoration, checks transitive axioms and runs `leanchecker --fresh`. It compares the elaborated statements and event table to the committed files. The public test uses only the sixteen `.public` and `.v4` files. To reproduce the separate regression with the signed inputs, use `bash application.sh "$work/official" "$work/fixtures"` or pass `--with-batches` first to `check.sh`. No production sources are patched.
