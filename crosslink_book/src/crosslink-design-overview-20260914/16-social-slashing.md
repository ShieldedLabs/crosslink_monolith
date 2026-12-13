<a id="part-v"></a>

# PART V — PUNISHMENT

<a id="section-16"></a>

## 16. SOCIAL SLASHING

There is no automatic slashing (sections 6, 11). Punishment of stake behind misbehaving finalizers is a user-coordinated hard fork.

<details>
<summary><strong>Rationale</strong>: why social</summary>

The protocol cannot agree on vote sets, and "well behaved" is fuzzy: a stall can never be proven permanent. The judgement is left to users, aided by visualization tools that inform but cannot decide.

</details>

### Hard constraints on how a slash may work

1. The updated roster must be a pure function of finalized PoW state plus the slashing config. It may not depend on any PoW data not already implied by shared certificates. Tendermint assumes every finalizer has an identical view of the roster, and side chains may validly disagree about recent PoW, so:
- the new roster cannot be derived from staking actions up to the activation tip, and
- it cannot use "the highest certificate the PoW chain points at", since chains may disagree on what that is.
2. Staking actions that have landed in the PoW chain must be respected.
3. PoS stores no ledger information of its own.

4. Application must be robust to users, miners and finalizers adopting the config at different times; no accidental hard forks from unspecified race conditions.

<details>
<summary><strong>Rationale</strong>: why landed staking actions must be respected; design virtues</summary>

Justice: most are unrelated to any slashed finalizer. Practicality: reclaiming them would need extra machinery. PR: in a long stall, ignoring them would look like a huge reorg.

**Design virtues (soft constraints).** Users should preference-cascade to the same input values, so fewer degrees of freedom is better. Users should be able to decide at a suitable resolution. Negligent stakers should be slashed and non-negligent ones not. Miners and finalizers should not be over-weighted in the decision. Roster computation should be cheap in memory and CPU. Forks should be deferred where possible.

</details>

### Triggering a slash

Node operators modify their config to list the finalizer(s) to slash and a PoW activation height. Every slash event is a hard fork; there is no default switch.

<details>
<summary><strong>Implementation detail</strong>: nudging nodes onto a fork</summary>

Currently nothing nudges a node onto a fork (a warning system may be added).

</details>

<details>
<summary><strong>Rationale</strong>: why a config, not something else</summary>

Two goals pulled in different directions: users should have a large amount of control, so the decision is not centralised; but it should also be easy for everyone to agree on the same thing and decide the same way, because divergent decisions mean multiple hard forks.

The alternative considered was having users edit the code directly. It was rejected because:
- the space of possible edits is too large to reach a Schelling point on;
- working through it exposed, as expected, many edge cases where it would be easy to produce a corrupt state, or one where an action on the PoW side rendered the PoS decisions meaningless — a tested implementation with a small set of inputs is far safer than something implemented and decided under time pressure;
- a config lets non-programmers have meaningful input.

A config with few degrees of freedom satisfies both goals: users decide, but there are few enough choices that they converge.

</details>

### Two components

#### The Incinerator (PoW chain)

Burns every bond delegated to the named finalizer(s) within a window reaching back two staking days from activation. Retarget history makes that set reconstructible. No partial slashing, no tunable amount.

#### The Sergeant-at-Arms (BFT chain)

Jails the named finalizer(s) from voting in current and subsequent rounds; their weight leaves the pool so the rest can reach two thirds.

### Bridging the fork: the "do not include by" height

Each certificate carries a "do not include by" PoW height, monotonically non-decreasing, which may only increase in the first certificate of a forked chain — the one embedding the slash config. The forked set resumes immediately on the BFT side while PoW transitions at one agreed height.

<details>
<summary><strong>Rationale</strong>: why the "do not include by" height</summary>

PoW must not be disrupted while nodes switch. BFT has stalled; old PoW blocks keep pointing at the last old certificate; once enough finalizers adopt the fork, the reduced set produces new certificates, which must not leak into PoW before activation.

</details>

### How nodes on different configs see each other

Votes are cryptographically namespaced by config, so nodes on different configs diverge immediately.

<details>
<summary><strong>Implementation detail</strong>: how the other side currently appears</summary>

Currently the other side looks like malicious nonsense. This should be improved so a node can recognise "well behaved, different worldview". [TBC.]

</details>

<details>
<summary><strong>Rationale</strong>: a big stick</summary>

A slash fork needs buy-in from essentially every node. Obvious cases behave like a network upgrade; splinter groups would leave no apparent canonical chain. The intended dynamic is that misbehaviour is obvious early and honest stakers retarget away in time — the threat moves stake, the burn is the fallback.

</details>

### Scenarios

<details>
<summary><strong>Other details</strong>: outright stall, flaky stall, spring cleaning, other malicious behaviour</summary>

#### Outright stall

BFT stops with identifiable offline participants. Available information stays consistent; probably the easy case — though one may actually be in the flaky case without knowing it.

#### Flaky stall

BFT stalls, resumes, stalls again; a gradient, not a category. Open: what happens if new certificates are produced between the creation of a slash config and its application?

#### Spring cleaning

No stall, but the stake-weighted share actually voting drifts down toward two thirds because some finalizers are permanently gone. From this perspective it may be fine for the fork to be merely a deadline by which stakers must have moved, rather than an actual punishment — i.e. analysis and application on a single block.

#### Other malicious behaviour

[TBC: not yet elaborated.]

</details>
