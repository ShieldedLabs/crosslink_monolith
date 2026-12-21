# Can the flat protocol meet the agreed requirements?

> **Earlier M3 study.** The owner later approved [`issuedOnly` for M3-08](../issued-only/README.md). The discussion of strict extraction below records the earlier requirement. The 17-bit grinding step remains in place.

The [M3 decisions](../REVIEW.md) require a certificate for every valid input and knowledge of a valid opening even for forwarded proofs. This study isolates two obligations. The running engine, wire format, verifier and accepted contract remain unchanged. Recursion is excluded.

## M3-07 · Will the honest prover always finish successfully?

At each WHIR level v4 tries up to 2^64 nonces. A nonce must pass a 17-bit check. The honest prover fails if that finite list contains no hit. We need a guarantee for every reachable honest state, including states absent from test fixtures.

* [`current_sampling`](FlatFeasibility.lean) proves an exact equivalence at every level for 1 through 1,024 signers. The row sampler fails if and only if **every** candidate fails the check. This leaves the existence of a hit open. We have no example of an honest failure.
* [`draws` and `direct_draws`](declarations.txt) prove that the index reader always returns the required number of in-range queries for the proposed counts, with no pending challenge. This covers every starting sponge. These theorems concern the index reader alone.
* `estimated_sizes` and `full` prove the maxima of the two **size formulas** for every valid pair of roster and signer counts. Both charge a full authentication path separately for every query. A proof that the writer fits the formula is still required.

| At 1,024 signers | v4 | Direct sampling proposal |
| --- | ---: | ---: |
| Query counts in order | 225, 56, 32, 23, 18 | 259, 65, 37, 26, 20 |
| Total queries | 354 | 407 |
| Nonce tokens | 5 | 0 |
| Maximum formula, bytes | 533,116 | 591,140 |
| Space below the 1 MiB limit, bytes | 515,460 | 457,436 |

**Recommendation for approval.** Prototype direct sampling under a separate, caller-pinned version. Take challenges directly from the transcript at every level. Omit the nonce token and its cached challenge. Use a distinct frame and domain, regenerate the fixtures and accept only the pinned version. The larger formula costs 58,024 additional bytes at full size. The proposal has no measured proving time or measured proof size yet.

[The sizing script](counts.sh) runs the pinned upstream [WHIR table generator](https://github.com/leanEthereum/leanVM/blob/029b584a0d74aa62dd1868b7aabda2a5ed406f16/crates/verifier/tests/whir_table/search.rs) in isolation. It keeps the reference engine's 128-bit input, rate and folding parameters and compares 17 bits of search credit with zero. [The table](counts.txt) lists the shape parameter followed by the two lists. Only rows 18 through 27 can occur in this model. The comparison checks the constants against a floating-point sizing calculation. It establishes no security level. The [WHIR paper](https://eprint.iacr.org/2024/1586) describes the underlying protocol.

Before adoption, prove honest execution and exact transcript agreement for every step. Bound the actual encoding, validate the reductions and justify both classical and quantum lifetime bounds, including the treatment of repeated attempts. Benchmark on full and sparse votes. The long-term 160-bit target remains separate.

## M3-08 · What if a relay only has the certificate?

A relay may receive a public vote, roster commitment, signer bitmap and accepted certificate, then forward the same bytes. Verifying this message requires no original signatures. The knowledge requirement applies to the mathematical extraction experiment.

* [`forwarded`](declarations.txt) applies in both models. Fix a forwarding program in scope. For **each** allowed input on which it always forwards an accepted pair, the **same** extractor must reproduce that exact statement and proof together with a valid opening with probability at least one minus the extraction error and distribution loss. The opening contains a valid roster and signatures for every selected key. It need not be the original prover's particular witness.
* This covers certificates supplied as prior information whenever the experiment allows them. A public issuance log alone gives no access to the signatures. If the experiment grants only public data to the joint execution, the bound still has to hold with that access. The theorem neither supplies an extractor nor proves impossibility.
* [`combine`](FlatFeasibility.lean) gives a sufficient proof rule. Bound failure on new requests and separately on exact history entries, then add those bounds. Both estimates must hold in **one** joint experiment with the same extractor, resource limit and public output guarantee. Copies outside that history still fall under the first estimate.

**Recommendation.** Keep strict extraction. Model the original issuance and any extraction during issuance explicitly, account for its work and state, and justify what survives for an exact later copy. Also cover admissible prior certificates whose issuance the experiment never saw. Do not assume private witnesses, silently give an extractor extra access, or exempt copies. Bring any proposed change to the [accepted scope](../../profiles/SUITES.md) back for review before implementation.

## Reproduce the checks

From `pq-fat-pointer`, prepare the pinned Lean dependencies and patched engine as in [the protocol checks](../README.md). Use distinct, previously unused directories. The development command needs Leap on PATH. The official run uses the version in `formal/lean-toolchain` and the prepared dependencies. It copies project sources into an empty build tree, disables Lake artifact restoration and runs the official `leanchecker --fresh` independently of the development run.

```sh
work=$(mktemp -d)
cd verification/protocol/feasibility
sha256sum -c source.sha256
bash check.sh --leap "$work/development"
bash check.sh "$work/official"
```

See [the replay record](replay.txt), [checked declarations](declarations.txt) and [source](FlatFeasibility.lean). The Rust comparison covers the original application and roster logic plus the sizing table. No new executable proof protocol is included.
