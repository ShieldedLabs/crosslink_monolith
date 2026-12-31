# M3-08 · What could the extractor actually see?

> **Earlier M3 study.** The owner later approved [`issuedOnly` for M3-08](../issued-only/README.md). The discussion of strict extraction below records the earlier requirement. The 17-bit grinding step remains in place.

**Flat proofs only. Recursion is excluded. Strict extraction remains open.** This study changes no protocol, validator duties, deployed code or security assumption. It retains the 17-bit grinding check and the agreed requirement for copies.

Alice proves a vote. Bob receives only the statement and proof and forwards them unchanged. The [strict experiment](../../../formal/FlatGames.lean#L74-L126) still requires a program, the extractor, to produce a valid signed batch for the exact statement. Bob and the verifier never need that batch.

**Allow an experiment to record a validated classical input when it runs the proving service that receives it.** An external prover can generate exactly the same public proof without sending the experiment that input. Starting with an earlier public certificate presents the same problem. The argument must account for both cases.

| What happened before submission | What this recorder can use |
| --- | --- |
| The experiment received a valid signed batch for this exact statement | The stored batch works even if the submitted proof has different bytes. The verifier still checks that proof. |
| The experiment received valid batches for the same vote and ordered roster with different bitmaps | It can combine the supplied signatures if they cover every selected key. It checks the target batch again. |
| Alice privately ran the same algorithm, or Bob already had an earlier proof | The public bytes alone supply no entry to this recorder. Knowing that a proof could have been honestly issued supplies no signed input. |
| A relevant input arrives after Bob submits | It cannot help with that submission. |
| The input fails application validation | No usable receipt. A validated input is useful even if the later attempt to prove it fails. |

## What Lean establishes

* **Proving boundary.** [The service](FlatService.lean#L60-L148) decodes the statement and batch, checks the full application relation, then runs the existing mathematical prover with its caller-selected configuration. It keeps the failure branch. An output in its support must come from that actual input. An arbitrary accepted certificate need not be an output of this service. Neither acceptance nor possible issuance grants access.
* **Who observes what.** The [client](FlatSchedule.lean#L23-L92) may adaptively use a managed service, run a private prover, import a public pair or make a local submission. A full event is a mathematical record. Only the [released observations](FlatSchedule.lean#L36-L53) reach the passive recorder. Earlier observations, the current public submission and its own coins are all its fallback can use. [Forgetting receipts](FlatSchedule.lean#L165-L179) gives exactly the original distribution of the entire measured public sequence. [A later call](FlatRouting.lean#L54-L88) cannot change an earlier answer.
* **Same public proof, different access.** For any honestly issuable proposed v4 pair, [the paired experiment](FlatPaired.lean#L152-L186) exhibits one valid input for which both routes output that pair with probability one. A recorder using only exact receipts fails with probability zero on the managed route and one on the private route. These statements concern this particular procedure. They neither prove nor assume that a different extractor is impossible.
* **One program for both origins.** [The mixed experiment](FlatExternal.lean#L155-L213) fixes a forwarding program before the choice of auxiliary input. A single extractor must pay for managed calls and handle every permitted earlier pair within its budget. The prior branch can record exactly that pair in the experiment's public history and require honest issuability. It still needs an algorithm producing a valid opening from the permitted public input. The [verifier replay study](../public-access/README.md) explains why adding a faithful verifier log brings no additional information.

The [archived Rust command](https://github.com/ShieldedLabs/crosslink_monolith/blob/990b277d86b17049f9dfbf7eb767eced2354c661/pq-fat-pointer/engine/src/main.rs#L180-L204) reads the batch to prove and only the statement and proof to verify. [Prover preparation](https://github.com/ShieldedLabs/crosslink_monolith/blob/990b277d86b17049f9dfbf7eb767eced2354c661/pq-fat-pointer/engine/src/flat/mod.rs#L174-L207) consumes signatures. The fixture service is an explicit test interface around this division of inputs. No claim is made that deployed private provers report their calls. The trusted chain supplies the expected roster commitment, with no assumption that it archives signed batches or proves how the roster was selected.

## When the bitmap changes

A target with 1,024 selected keys can be covered by two earlier requests, each with 896 signers. In the test the first omits the first 128 keys, and the second omits the last 128. The 768 signers in both count once.

| Earlier validated requests available | Distinct selected keys covered | Missing |
| --- | ---: | ---: |
| Neither | 0 | 1,024 |
| First only, including a repeat of it | 896 | 128 |
| Second only | 896 | 128 |
| First and second | 1,024 | 0 |

On an exact statement miss, the [selection rule](FlatSelection.lean#L38-L78) compares the complete 76-byte vote and the ordered key and stake bytes of every roster entry. A commitment match alone is insufficient for this route. Each selected 48-byte key must have a signature in an earlier, validated managed request. The [proof of this condition](FlatSelection.lean#L94-L147) uses whole valid input batches. It assumes no access to a separate signing log. [The final check](FlatSelectedGame.lean#L17-L54) revalidates the reconstructed witness against the target statement, including its bitmap and strict stake quorum. Original signature bytes need not be unique. Any valid witness for the statement satisfies the goal.

For an accepted proposed v4 submission, [success](FlatSelectedGame.lean#L69-L113) is equivalent to an earlier exact statement receipt **or** full key coverage under this rule. The [probability of strict failure](FlatSelectedGame.lean#L120-L206) equals the probability of selecting an accepted submission lacking both. This applies even when the chosen position depends on the entire public sequence. There is no division by the acceptance probability. The [lifetime bound](FlatOnline.lean#L151-L179) charges all positions without assuming independence.

[Zero error and zero public distribution loss](FlatSelectedGame.lean#L206-L223) follow for this recorder if the experiment has an in-scope client, the joint cost fits and every supported accepted submission is covered. The general protocol has no such coverage guarantee. [One affordable, genuinely issuable prior certificate](FlatSelectedGame.lean#L225-L249) already rules out this specific recorder as the complete solution in the mixed experiment.

## What the model charges and what remains open

The [literal archive](FlatArchive.lean#L100-L141) charges 238 statement bytes plus 6,886,614 signed bytes for one full request, or **6,886,852 bytes** before metadata. Repetitions count again. The [meter](FlatOnline.lean#L31-L66) requires a reserve covering every supported execution. It charges a step per retained byte and eight storage bits per byte. Original work and extra costs are explicit parameters. The actual cost of validation, indexing, comparisons, auxiliary information, queries, temporary storage and output still needs justification. These numbers describe a security experiment. No node needs to operate this archive.

Both [adversary models](../../../formal/FlatGames.lean#L14-L65) use a finite sequence of measured classical events here. Realising the distribution with the allowed operations and costs is a separate obligation in each model. The experiment neither copies private quantum state nor reads a coherent hash query history. The proof does not establish a quantum extractor, a concrete security level, compact proof soundness or perfect completeness.

**Recommendation.** Keep strict extraction. Require a justification whenever an argument uses access to the prover. Test every proposed solution on a relay whose auxiliary input already contains a valid public pair. A requirement that all honest proofs pass through the experiment, or an exception for pre-existing proofs, would change the security claim and requires separate review.

## Guide for human review

These links organise the supporting statements under existing [audit questions](../../register/README.md). All 58 M2 human audits remain pending. This study cannot sign off an M2 declaration or approve the M3 design.

| Question | Check in Lean | What still needs evidence |
| --- | --- | --- |
| [SEC-02](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/SEC-02) and [THR-10](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/THR-10) | [The same extractor for both origins](FlatExternal.lean#L160-L203), [failure on a prior copy](FlatSelectedGame.lean#L228-L251) | An affordable method for accepted pairs without observed input, including copies from before the experiment. |
| [SEC-07](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/SEC-07) | [Signature provenance](FlatSelection.lean#L56-L85), [the actual selected keys](FlatSelection.lean#L121-L146), [coverage and error](FlatSelectedGame.lean#L152-L204) | General coverage or a method that handles missing keys for the submitted bitmap. |
| [SEC-08](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/SEC-08) | [Measured events](FlatSchedule.lean#L23-L53), [erasing instrumentation](FlatSchedule.lean#L170-L180) | A separate model and joint distribution proof for new individual signing queries. This study observes only complete proving requests. |
| [SEC-03](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/SEC-03), [SEC-04](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/SEC-04) and [TRUST-02](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/TRUST-02) | [Client interface](FlatSchedule.lean#L149-L166), [passive access](FlatRouting.lean#L30-L83), [resource charges](FlatOnline.lean#L31-L66) | Concrete programs, permissions, costs, reductions and lifetime bounds for each model. |

## Reproduction

Use the [M3 prerequisites](../EVIDENCE.md#reproduction) in a trusted checkout with the pinned dependencies, Lean 4.35.0 and a matching Leap installation for development. Run from `pq-fat-pointer/verification/protocol/issuance`. Existing M3 fixtures with the recorded digests can replace the first build.

```bash
work=$(mktemp -d)
bash ../check.sh "$work/fixtures"
bash kernel.sh --leap "$work/dev"
bash check.sh "$work/official" "$work/fixtures"
```

[The check](check.sh) starts with an empty project output directory, disables Lake artifact restoration, compiles the local proof closure with stock Lean, checks [transitive axiom use](OriginAudit.lean), runs `leanchecker --fresh` and compares the [elaborated statements](declarations.txt). The [source list](source.sha256) pins the inputs and scripts. [The external digests](inputs.sha256) and parent manifests pin the local dependencies.

[The Rust driver](driver.rs) runs in a scratch copy of the engine. For each of [eight signed fixtures](pairs.tsv) it generates and verifies the proposed v4 proof twice, with and without returning a receipt. Both outputs must equal the pinned proof. For [two bitmap examples](joins.tsv) it generates and verifies four valid source proofs per example. The two controls change a stake or use a different vote. Each alone is ineligible to supply missing keys.

[The Lean adapter](OriginCases.lean) checks the observer on supplied requests. [Both readers](cases.sh) receive the public target and the test requests in a directory without a target batch. They reconstruct the full target independently. Only the harness compares their outputs to the original batch. Tests also cover duplicate sources, missing data, private calls, public receipts, truncated input, a damaged signature and an explicitly simulated generation failure. Rust verifies the compact equations. Lean executes the public projection and signed-witness checks here. The independent M4 verifier and Rust correspondence proofs remain future work.

The [fixture script](cases.sh) limits each generator and observation process to 8 GiB of virtual address space. The Lean interpreter maps the imported proof libraries. Run it with one worker and a 32 MiB thread stack. The test handles each control input separately, keeps only coverage flags between comparisons and converts the first reconstructed result to a compact byte array before checking the reverse order. These settings concern reference tests only. The limit is per process, with no claim about the total resident memory of concurrent tests.

See [run evidence](replay.txt) and [source and combined fixture digests](splits.sha256). The [signed application regression](../public-access/application.sh) is separate. None of these tests obtains hidden signatures from a public proof.
