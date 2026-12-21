# M3-08 · What can the extractor see?

> **Earlier M3 study.** The owner later approved [`issuedOnly` for M3-08](../issued-only/README.md). The discussion of strict extraction below records the earlier requirement. The 17-bit grinding step remains in place.

**Keep strict extraction, including exact copies. The general proof remains open.** This study concerns one flat BLINCS-128 certificate. Recursion is excluded. No node acquires a logging duty and no proof, verifier or protocol parameter changes.

Alice collects 1,024 signatures, makes a proof and sends it to Bob. Bob forwards the public statement and proof. Neither Bob nor the receiving verifier needs the signatures. The [security experiment](../../../formal/FlatGames.lean#L177-L199) has a different job. When the verifier accepts, the experiment must also be able to produce a valid roster and a valid signature for every marked position, subject to its stated error and resource bounds. Any valid opening for those exact statement bytes suffices.

## Where the proof stands

| What the security experiment saw | What Lean establishes | What is still needed |
| --- | --- | --- |
| A proving call whose signed input it was entitled to read | It can check that input, keep it and reuse it on an exact later copy. | Justify that access for the actual call. Pay for the check, storage and every later lookup. |
| An earlier proof, without the signed input | A record containing only public pairs gives the checked recorder no opening. | Justify extraction from other permitted observations, if any. |
| A certificate already public at the start, with no private information about its creation | For the [public relay](FlatAdvice.lean#L92-L171), strict extraction is equivalent to one permitted program that can produce a valid opening from the public bytes on every accepted input in scope. | Supply that program and its proven budget, or explain what additional access the security model justifies. Neither existence nor impossibility follows here. |

The third row is the main obstacle. Even restricting this test to previously issued proofs leaves the opening requirement in place. Choosing an opening separately after being told that a particular proof was issued would change the order of the quantifiers. A single extractor for Bob's forwarding program must work **before** seeing which certificate Bob gets.

**Recommendation.** Keep the third row as an explicit test in both adversary models. Do not silently give the extractor Alice’s private input, require Bob to store it, or exempt copies. A change to allowed prior information, access, or the strict rule needs separate review before protocol adoption. The [control experiment](FlatAdvice.lean#L249-L297) shows why this matters. A program returning no opening ever can satisfy `issuedOnly` on a nonempty history of exact issued copies. It fails the strict rule there.

## What is in the proof?

In the proposed v4 format, the ordered keys and stakes are public. The [prefix theorems](FlatPayload.lean#L48-L83) identify the 52 bytes per roster member after the 12-byte header and show that successful honest generation writes its own roster. For 1,024 members that accounts for 53,248 bytes of the payload.

The test adapter takes a **separate** file containing one presence byte per position and 6,656 bytes for each selected signature. It [reassembles the signed batch](FlatPayload.lean#L85-L129) using the proof’s roster. With all 1,024 selected, this file is 6,816,768 bytes and the canonical disclosed batch is 6,886,614 bytes. These are test encodings. They establish no lower bound on proof size, extraction work or memory in other representations.

For arbitrary accepted proofs, [`opening_rows`](FlatPayload.lean#L130-L150) distinguishes a matching roster from two different rosters with the same commitment. The proof never assumes that equal digests imply identical rosters. [`read_iff`](FlatRelay.lean#L25-L47) equates successful extraction in M2 with the independent signed-batch predicate. Parsing the frame or just returning keys does not meet it.

## Conditions for using the results

### A previous issuance

* [`observed_iff` and `observed_opens`](FlatObservation.lean#L20-L96) use classical proving-call bytes that the experiment was permitted to observe. The recorder validates them against the statement. A public pair alone creates no entry. A hidden call stays hidden. A valid signed input establishes an opening only for the same statement. Verification of the proof remains a separate predicate.
* Use one journal per system and caller-pinned configuration. [The lookup](FlatIssuance.lean#L18-L90) uses both byte strings and only the earlier prefix. It returns the first matching attempt. In the general model a missing or invalid recorded answer is charged even if a later attempt succeeded. The checked recorder discards invalid inputs, leaving unmatched submissions to its fallback.
* [`lifetime`](FlatIssuance.lean#L103-L155) bounds the chance of **any** extraction failure by adding the per-record bounds and the bounds for unmatched submissions. An earlier failure is counted once across copies. The proof allows correlated, adaptive choices under one joint distribution. [`checked_lifetime`](FlatObservation.lean#L97-L121) removes the matched term when all retained entries came from the checked recorder. It leaves all unmatched cases open.
* [`strict_of_session`](FlatIssuance.lean#L202-L251) transfers the result to the original strict definition. The same extractor must realise the joint experiment for all allowed inputs. Account for every operation and bound the change to the public output distribution. A list of observations does not prove that the recorder had permission to read them, that the generating process was causal, or that the simulation was efficient.

### A pre-existing certificate

[`strict_iff`](FlatAdvice.lean#L117-L171) requires a nonempty test and combined error and distribution loss below one. The public relay always returns its input exactly. [`v4_issued`](FlatAdvice.lean#L172-L191) uses the proposed completeness goal to derive nonemptiness for the v4 instance. That goal is still open. [`PublicSlice.necessary`](FlatAdvice.lean#L193-L247) gives the implication for any broader experiment containing this relay, **if** its extractor can be run from the pair alone at the required cost. The resulting error includes the permitted change in public distribution.

Two stronger statements need additional assumptions.

1. If the model covers **every** fixed pair of admissible lengths as prior information, [`soundness_iff`](FlatRelay.lean#L102-L147) says that a soundness error below one requires every accepted pair to have a true statement. A relay can submit each fixed pair with probability one. [`binding_iff`](FlatRelay.lean#L148-L165) gives the corresponding uniqueness statement when a second statement is also covered. Both use the fixed acceptance predicate and a bound for each auxiliary input separately. This coverage is an explicit hypothesis. A distribution that samples inputs or fresh oracle state inside the experiment needs its own argument.
2. A uniform reader for **all** such pairs can run after an arbitrary public submission, with exactly the same public output law. [`reader_equivalence`](FlatComposition.lean#L23-L102) gives both directions at zero distribution loss under the stated simulation and budget conditions. A reader limited to honestly issued certificates does not give this stronger premise.

### Resources and models

[`Cost`](../../../formal/FlatGames.lean#L20-L64) tracks steps, storage, advice, hash queries, signing and proving calls, gates, qubits and coherent hash queries. Give the adversary and extractor separate limits. Count preprocessing and the complete joint run, including calls into the original program and the work of checking, storing and returning answers.

* The illustrative [copy budget](FlatAdvice.lean#L39-L51) for `n` bytes charges `1 + n` steps and `8 × n` bits each of storage and advice. A 238-byte statement plus a 1 MiB proof takes at most 1,048,814 bytes. The two input slice lengths are public. This test fixes units and supplies no production budget.
* The [literal journal](FlatIssuance.lean#L156-L229) reserves the retained payload plus separately charged working space. One full 1,024-signer entry occupies `6,886,852 + proof length` bytes before metadata. A compact representation would need a different accounting proof. The extractor is a mathematical algorithm in the security argument. Validators have no obligation to allocate this space.
* In the classical model no quantum resources are available. In the quantum model the hash interface permits coherent queries. Proving requests, signing requests and submitted bytes stay classical. These results reason about distributions of measured classical outputs. They grant no copy of a quantum register and no classical transcript of coherent queries. Both models need actual program semantics, access rules, numerical budgets and lifetime error bounds.

For comparison, upstream leanVM’s [formal experiment](https://github.com/leanEthereum/leanVM/blob/5693a0f899bf77f02e59c567e88c8ac22302555a/formal/Security/LeanVmSoundness.lean#L42-L65) starts an empty query record and supplies the adversary’s recorded transcript to its extractor. That record cannot supply an earlier execution it never witnessed. Its [stated scope](https://github.com/leanEthereum/leanVM/blob/5693a0f899bf77f02e59c567e88c8ac22302555a/formal/LIMITATIONS.md#L5-L16) uses a classical random-permutation model. A concrete BLAKE3 argument and quantum analysis remain separate obligations here.

## Audit map

These are supporting results for the [existing review queue](../../register/README.md). No audit is signed off here.

| Review question | What a human should check |
| --- | --- |
| SEC-02 | Is the private output exactly the required application witness? Must the same extractor handle every allowed prior certificate? |
| SEC-03, SEC-04, TRUST-02 | What prior advice is actually allowed? Who sees a proving call? Does every proposed simulation pay for the complete run under the appropriate model? |
| SEC-05 | Is forwarding a second statement in scope? Does the fixed-input interpretation match the intended binding guarantee? |
| SEC-06, SEC-07 | Is the same roster commitment required for the exact submitted bitmap? Are any assumptions about commitment binding explicit? |
| TRUST-01, IMP-04 | Check the [elaborated statements](declarations.txt) and [replay record](replay.txt). The Rust test adapter has no implementation correspondence theorem. |

## Reproduce

Prepare the [pinned Lean packages and Rust engine](../README.md) first. From `pq-fat-pointer/verification/protocol/relay`, use new directories for the two runs. The first command after setup uses Leap during development. The official script builds project modules from source in an empty tree, disables Lake artifact restoration, audits transitive axioms and runs stock `leanchecker --fresh`.

```bash
work=$(mktemp -d)
bash kernel.sh --leap "$work/dev"
bash check.sh "$work/official"
```

To reuse the eight signed inputs from the earlier M3 protocol checks, supply their directory as a second argument to `check.sh`. The script checks the pinned file digests, rebuilds the vector driver, verifies both proof formats and reruns the Lean and Rust comparisons. It never reads a prior Lean build from that directory.

[The test results](cases.txt) use `V` for the valid stored batch, `B` for an invalid recorded answer, `F` for the fallback marker and `-` for a missing reply. Each row compares [Lean](RelayCases.lean) with an [independent Rust byte reader](cases.rs) on 19 routing cases, including first-match failures, future observations and edits to the vote, bitmap, root, proof body or header. The harness always supplies the original signed input separately. It tests agreement and reconstruction, leaving extraction from a public certificate open.
