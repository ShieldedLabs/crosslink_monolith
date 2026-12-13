<a id="part-i"></a>

# PART I — WHAT CROSSLINK IS AND WHY

<a id="section-1"></a>

## 1. PURPOSE

Crosslink adds a proof-of-stake BFT (Byzantine fault tolerant) layer whose only job is to finalize the proof-of-work chain. It does not replace proof of work and it does not carry the ledger. It periodically reaches agreement that a specific PoW block is final.

<details>
<summary><strong>Rationale</strong>: the problem, and the five goals the design serves</summary>

Zcash is a proof-of-work chain, and proof of work gives only probabilistic finality: reversing a block grows ever more expensive, but there is never a moment at which it is definitively settled. In practice the tip of the chain can thrash — small reorganisations near the head as competing blocks race.

The rest of the design is arranged so that:

- this agreement has teeth (nodes will not reorg past it),
- proof of work remains the primary system, so that if the BFT layer fails the network decays gracefully back to plain PoW,
- stake is genuinely at risk, so finalizers can be held to account,
- all of this is done privately, in keeping with Zcash, and
- the whole thing is robust to malicious peers.

Most specific choices below are downstream of one of those five goals.

</details>
