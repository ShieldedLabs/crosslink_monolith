# M3-08 · When a relay forwards a certificate

**Historical extraction study, flat proofs only.** The [revised SEC-02](../../profiles/SUITES.md) requires aggregate unforgeability. Extraction is now optional, including for flat proofs. The remainder documents the earlier `issuedOnly` proof route in both adversary models. Its copy rule never excuses false attribution. [REC-04](../../recursion/REVIEW.md) permits forwarding without receipts. The [nine M3 requirements](../REVIEW.md) are agreed. Their declaration audits and protocol adoption remain open.

Alice proves a vote with 1,024 signatures. Bob receives just the public statement and proof. He forwards them unchanged. **Bob and the verifier need neither the signatures nor an issuance log.** If the security experiment independently established Alice's earlier honest issuance, it need not extract an opening again from Bob's submission.

The exception applies to a pair of byte strings under one fixed system and configuration. An honest issuance of one proof for a vote grants no general exemption for that vote.

| Submission | What the security argument owes |
| --- | --- |
| Verification rejects | No successful certificate. A receipt can never override rejection. |
| The statement and proof match a credited honest issuance byte for byte | No new extraction. The prior call must actually have produced that result from a valid input. |
| Same statement, different proof | Full extraction unless that exact new pair independently qualifies. |
| Different vote, roster size, bitmap or roster root | Full extraction on an accepted pair unless it independently qualifies. The caller still checks its own pins. |
| Exact copy in an inbox, in advice or from a private call, with no independent history | Full extraction. A public copy alone supplies no evidence of its origin. |
| A call completes later, fails, uses another profile or produces another pair | That call supplies no exception. Two records cannot be spliced together. |

An opening is a **valid** ordered roster and a valid signature for every selected key on the submitted vote. It need not reconstruct the unique original file. A proof of knowledge concerns a program interacting with a specified experiment. The verifier has no witness recovery function, and there is no privacy or impossibility claim here.

## What changed in Lean

The [original M2 rules](../../../formal/FlatGames.lean#L96-L171) distinguished two predicates. `Issuable` means some valid witness could have led to this proof. `Prior` under `issuedOnly` also requires membership in the history fixed for that auxiliary input. Possibility alone cannot establish that a call occurred. The [M2 strict goals](../../../formal/FlatGoals.lean#L27-L49) and their original review fingerprints stay intact.

1. [Setup](FlatPrior.lean#L81-L109) runs the specified honest service before submission. At every possible setup outcome, each credited entry must come from an earlier successful managed call. `Experiment.issued` also requires acceptance. A setup may omit entries, which increases the extraction obligation. The public receipt contains just the configuration, statement and proof. The receipt itself supplies no witness. Any access through the program or its auxiliary input still needs a separate justification.
2. [Ordering](FlatPrior.lean#L111-L165) preserves the exact earlier distribution under any later program. [Composition](FlatIssuedLifetime.lean#L25-L69) bounds unexplained accepted outputs using that very sampled history. The same extractor must work before knowing the seed, the auxiliary input or the event a reviewer tests. The bound includes unsuccessful generation attempts.
3. [Security goals](FlatIssuedGoals.lean#L25-L69) keep the original false-acceptance and two-statement tests on every submission. [The difference](FlatIssuedGoals.lean#L71-L108) is precisely a restriction of the extraction failure event to pairs outside the credited history. Empty history restores strict extraction. [The single-call example](FlatIssuedExample.lean#L79-L155) proves that three identical public views can have different duties. Its tiny relay deliberately returns no witness. It is conditional on a successful honest call and illustrates the distinction only.
4. [The implementation theorem](FlatIssuedExecution.lean#L23-L101) gives the same goals for Lean and Rust once both implement the mathematical verifier on every supported input. The review classifier takes the verification result as an input. A match never grants acceptance. No validator logic changes.
5. [Transfer](FlatIssuedTransfer.lean#L20-L70) requires that every exemption in the proved experiment is already credited in the real one on the translated input. A simulation cannot introduce a new excuse. The adversary model stays fixed.

### What an honest issuance means

The experiment's setup represents actual earlier service invocations, including independently established honest issuances before the relay starts. A managed call is a role in that model. It requires no designated real-world proving provider. A private run with no independent evidence of its origin is an outside call. A claim that a certificate was seen before, a matching proof in a cache or an existential proof of issuability cannot promote it. A later action cannot give an earlier submission credit. In this version the credited list is fixed for a run. A later submission can use a later prefix only after proving that prefix is faithful.

**Open assumption.** The model still needs a realisation with a faithful choice of initial information, boundaries, costs and timing in each adversary model. The Lean condition compares every supported setup outcome against the specified client. It cannot certify the real origin of that client's inputs or that a proposed history represents reality. A setup chosen after seeing the submission would violate the intended experiment. Any reduction that needs private state must justify and pay for that access separately.

The two model parameters require separate classical and quantum arguments. The probability laws record observable outcomes. They do not establish that a joint experiment is efficient or physically realisable, including for quantum side information or superposition queries.

### What remains protected

The verifier always checks the exact statement and proof. The caller pins the vote, roster size and commitment supplied by the chain. The submitted bitmap still selects distinct roster positions with distinct keys and strict stake quorum. The cryptographic argument must still cover [truth of the submitted statement](FlatIssuedGoals.lean#L170-L179) and binding, even on earlier pairs. Under the fixed-hash model, allowing arbitrary fixed pairs as auxiliary input and covering their forwarding programs gives a particularly strong truth obligation. That implication supplies no security estimate.

The separate external endorsement argument asks whether the marked keys really signed. [The earlier-input theorem](FlatIssuedRecord.lean#L43-L128) uses the input to the recorded call. It either gives the required evidence or identifies a different ordered roster with the same commitment, or a selected uncompromised key with a valid signature but no matching vote action in the initial record. Evidence of earlier signing by that cutoff is distinct from a claim about the exact signing time.

[The conditional bound](FlatIssuedAuthority.lean#L85-L144) adds the two earlier risks to extraction error, roster error, four signing errors and distribution loss. It uses the same extractor for every permitted input of one program. The real law carries the earlier risks. The joint law carries the remaining extraction and signature tests. The result needs accurate signing records, sufficient lifetime capacity, the external compromise bound and total verifier correspondence. None of these records are node inputs. [Two separate votes](FlatIssuedTransfer.lean#L72-L101) require a common authoritative roster and a cap covering both compromise sets. No consensus or roster-selection rules are formalised.

[Repeated observations](FlatIssuedLifetime.lean#L71-L119) may be correlated. Charging a distinct earlier pair once requires a bound covering *any* use of that pair across the run. Each marginal must include the full prefix and its costs. This leaves concrete lifetime errors open.

## Copies of unknown origin

Bob forwards the pair Alice just proved. Compare two ways he could receive it.

* **Recorded call.** The experiment actually runs the honest service on Alice's input. An exact accepted result qualifies for the exception.
* **Preloaded bytes.** The same statement and proof arrive through the program's initial information. There is no established prior issuance in this run. If the verifier accepts, the knowledge claim must cover extraction.

The [same-pair theorem](FlatIssuedInbox.lean#L281-L302) compares both inputs in one experiment. Bob's program and the code supplying an opening see the same bytes and the same side input. Neither sees the origin marker. The costs can differ. A service call incurs an additional charge, even [when it fails](FlatIssuedInbox.lean#L267-L280).

### When the distinction matters

An exception on one submission can leave the overall knowledge guarantee unchanged. [Lean proves the equivalence](FlatIssuedInbox.lean#L21-L48) under two conditions.

1. For each program and each input in scope, there is an input for that same program with **no credited history**, also within budget.
2. For every extractor, its entire joint distribution on these inputs agrees, including both the public output and the opening. Agreement on just the public bytes does not establish this premise.

The extractor is chosen once per program. Its failure bound on the uncredited input then applies to the strict opening test on the original input. Its cost and public-output bounds still apply on the original input. This proves the equivalence for [one explicit family](FlatIssuedInbox.lean#L97-L165) that permits arbitrary prior bytes. The [service-only example](FlatIssuedInbox.lean#L374-L381) lacks such an uncredited input.

In a [restricted relay experiment](FlatIssuedInbox.lean#L304-L372), the reader can see only the two public byte strings. If a knowledge proof covered this experiment and the full input budget, **one reader would have to supply a valid opening for every accepted pair**, up to the stated error. This is a necessary condition on the claim. The theorem supplies no reader and draws no conclusion about whether recovery is possible. The ordinary verifier and a forwarding node have no such duty.

### Scope and costs

The [setup](FlatIssuedInbox.lean#L167-L265) permits arbitrary preloaded data or one actual service call fixed by its input. Its proof covers every supported result of that call, including failure. No output is selected in advance. The counter charges one presence byte, the statement and the proof as both advice and storage. A 238-byte statement and a proof at the 1 MiB cap therefore use 1,048,815 bytes in this model. The extra tag belongs only to the experiment. The wire format is unchanged.

The side input and costs are parameters. A concrete implementation must justify the work, memory and query bounds, including all preprocessing, side information, original program runs, physical access and service work. A probability law for measured results gives no procedure to duplicate quantum state. The theorem compares alternative executions. It assumes no cloning. Access to an original program, a private service or correlated side information could change the joint law. Requiring the same bytes to arise with the same side information in an uncredited run needs an independent argument in each model.

## Human review

[Read the 84 printed Lean statements by topic](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#issued/M3-08) or [try the rule on a forwarded proof](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#rules/M3-08). The statement guide follows the output of [IssuedAudit.lean](IssuedAudit.lean). The 413 declaration checks include generated helpers. They do not count completed reviews.

The following links supplement the [frozen 58 M2 audit questions](../../register/README.md). Every item in this table awaits human review. The [elaborated statements](declarations.txt) and [source digests](source.sha256) identify the exact version. No prior human approval transfers.

| Review alongside | Statements to check | Human judgement needed |
| --- | --- | --- |
| SEC-02, THR-10 | [Faithful and origin](FlatPrior.lean#L105-L152), [failure and frequency](FlatIssuedGoals.lean#L71-L169), [three origins](FlatIssuedExample.lean#L105-L155) | Can only a genuine earlier issuance excuse this exact pair? Does an unknown copy still require a witness? |
| SEC-03, SEC-04, THR-10, TRUST-02 | [Budget and access](FlatIssuedInbox.lean#L97-L165), [setup](FlatIssuedInbox.lean#L184-L265), [obligation for public inputs](FlatIssuedInbox.lean#L304-L372) | Are the uncredited input and the whole joint law available on the stated budget? What authorises any additional access? |
| SEC-01, SEC-03, SEC-04, SEC-05, TRUST-02 | [ProtocolGoals](FlatIssuedGoals.lean#L25-L64), [composed](FlatIssuedLifetime.lean#L25-L69) | Are the systems, setup, adversary and extractor access, costs and close distributions adequate in both models? Is honest error still zero? |
| SEC-06 through SEC-09, THR-03, THR-11 | [Earlier risks](FlatIssuedRecord.lean#L43-L61), [Authorisation](FlatIssuedAuthority.lean#L36-L78), [unattested](FlatIssuedAuthority.lean#L118-L144) | Do the original signing history and the actual submitted bitmap carry all the application obligations? |
| THR-05, IMP-04 | [MachineGoals and same_goals](FlatIssuedExecution.lean#L44-L101), [decision](FlatIssuedPolicy.lean#L52-L85) | Does verification stay independent of the experiment and include malformed inputs and faults? |
| THR-07, THR-12, THR-13 | [lifetime](FlatIssuedLifetime.lean#L71-L119), [transfer and pair](FlatIssuedTransfer.lean#L20-L101) | Are repeated attempts charged, history inclusion in the right direction and cross-observation assumptions explicit? |

**Before adoption.** Justify a bounded general extractor for every other accepted pair, including unknown copies, and supply explicit security assumptions and lifetime bounds in each model. The [proving request study](../issuance/README.md) covers some accessible inputs only. Preserve M3-07 perfect completeness and 17-bit grinding. Universal nonce success is still open. The independent executable Lean verifier and full portable Rust correspondence through Charon and Aeneas are later milestones.

## Reproduction

Use the [M3 prerequisites](../EVIDENCE.md#reproduction), the pinned local Lean packages and a populated Cargo cache. The local repository must contain [the native source revision](https://github.com/ShieldedLabs/crosslink_monolith/tree/6d25581da3c41b43c1e8a5defb49fd030744cca2/pq-fat-pointer). The local `engine/upstream` must contain the leanVM revision in that version of [setup.sh](https://github.com/ShieldedLabs/crosslink_monolith/blob/6d25581da3c41b43c1e8a5defb49fd030744cca2/pq-fat-pointer/engine/setup.sh). The native harness exports tracked sources with `git archive`, prepares the patched engine in scratch space and checks its [input digests](engine.sha256). It leaves the working tree and the historical M3 manifest alone.

Run from `pq-fat-pointer/verification/protocol/issued-only`. Leap is optional for development and can use substantial temporary disk space during its first dependency conversion. Use a separate new output directory for every official replay. Keep the stock Lean binary directory first on `PATH` for standalone tests that discover the standard library by running `lean --print-prefix`. The official harness sets that order explicitly.

```bash
run=$(mktemp -d)
bash kernel.sh --leap "$run/development"
bash check.sh "$run/official"
```

The official command needs only stock Lean, Rust and the existing test dependencies. [kernel.sh](kernel.sh) rebuilds the project from source with Lake artifact restoration disabled. It checks transitive axioms, audits the statements and runs `leanchecker --fresh` over their import closure. The harness compares the results with the checked-in declarations. An optional second argument to `check.sh` can supply an existing pinned fixture directory.

[The native test](native.sh) generates and verifies proposed v4 certificates. The [public comparator](cases.sh) gives the Lean and Rust test programs only the two public files per fixture. Variants of the earlier history and the rejection flags are synthetic. These are routing tests, separate from Rust verification of the compact proof and the [signed application regression](../public-access/application.sh). See the [decision table](cases.tsv) and [run evidence](replay.txt).

The [accounting comparison](inbox.tsv) adds 48 cases. The [Lean](InboxCases.lean) and [Rust](inbox.rs) programs check nine counters on eight public inputs, an absent result, an empty pair, the proof cap and one byte over the cap. Each input uses both access paths and two synthetic work schedules. These comparisons exercise the arithmetic. They do not measure or certify a physical resource bound.

### Optional roster pilot regression

The existing [portable Rust pilot](../../rust/README.md) checks roster admission. To reproduce its additional record in `replay.txt`, use the completed official directory above and the [pinned extraction prerequisites](../../rust/README.md#reproduce-on-x86-64-linux). Run from this directory using the same absolute `run`. This checks that the earlier admission theorems and the current goals load together. It does not establish correspondence for the full compact verifier.

```bash
(
  set -euo pipefail
  : "${run:?use the completed official replay directory from above}"
  v=$(realpath ../..)
  f="$run/official/formal"
  a="$run/pilot"
  j="$run/join"
  unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
  export ELAN_TOOLCHAIN LEAN_PATH
  ELAN_TOOLCHAIN=$(cat "$f/lean-toolchain")
  bin=$(dirname "$(elan which lean)")
  export PATH="$bin:$PATH" LEAN_NUM_THREADS=6 RUST_MIN_STACK=8388608
  bash "$v/rust/check.sh" --work-dir "$a" --replay-imports
  cmp "$f/PilotDecoded.lean" "$a/PilotDecoded.lean"
  mkdir "$j"
  cp "$f/PilotBridge.lean" "$v/Admission.lean" "$v/RunAdmission.lean" "$j"
  cd "$j"
  LEAN_PATH="$j:$f:$(cat "$f/lean.path"):$(cat "$a/lean.path")"
  "$bin/lean" -t0 -o PilotBridge.olean PilotBridge.lean
  "$bin/lean" -t0 -o Admission.olean Admission.lean
  cat > Coexistence.lean <<'LEAN'
import IssuedAudit
import RustAudit
import Admission
#print axioms Admission.execute_agrees
#print axioms Admission.admit_typed
#print axioms Admission.compare_rosters
#print axioms FlatIssued.same_goals
#print axioms FlatIssued.Setup.origin
#print axioms FlatIssued.copies_iff
#print axioms FlatIssued.Inbox.faithful
#print axioms FlatIssued.Inbox.all_accepted
LEAN
  "$bin/lean" -t0 -o Coexistence.olean Coexistence.lean
  "$bin/leanchecker" -v PilotBridge Admission Coexistence
  python3 -B "$v/check_admission.py" --formal "$f" --lean "$bin/lean" \
      --aeneas "$j/RunAdmission.lean" --evidence "$j/admission.tsv"
  awk '$2 == "admission.tsv"' "$v/protocol/issued-only/replay.txt" | sha256sum -c -
)
```
