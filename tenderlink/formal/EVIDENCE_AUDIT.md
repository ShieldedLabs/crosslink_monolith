# Tenderlink evidence admission and retained-row correspondence audit

## Result and boundary

**No reachable tenderlink core agreement violation was established.** The reviewed
admission and row guards support a smaller, useful proof interface: authenticated,
current, signer-aligned rows imply historical kernel certificates. Complete
packet support is a stricter replacement policy, not an extra premise needed to
make an already authenticated row authentic.

The independent findings/qualifications are:

1. **The verified-outer optimization is internally established, not a public
   caller-supplied verification flag.** Its exact-byte equality, membership and
   height checks are enforced before reuse. The separate checked-body token does
   not grant signature, certificate, or application-validity authority.
2. **The old detailed model is not a universally permissive Rust abstraction.**
   It excludes false `Invalid` judgments and omits some fresh same-ID `Valid`
   propagation to a live slot. Its previous simulation results remain results of
   those exact models; they must not be upgraded into a Rust coverage claim. The
   general agreement kernel and successful-`Valid`-only validity theorem do not
   depend on those restrictions. The separately reported receive/timeout cut is
   an unclosed proof obligation, not established reachable extra behavior.
3. **Qualified key-admission lifecycle gap:** the host's FeaturenetUpgrade3
   small-order-key check is enforced for newly admitted staking actions, but is
   not a blanket validation of all keys in the active tenderlink roster. Legacy active
   bonds and reward banks pass through aggregation/roster selection without that
   check. If unsuitable positive-weight legacy keys exist in an active roster,
   their weight must be treated as adversary-usable, not as unforgeably honest.
   The source trace establishes that qualification, not an existing live key,
   a violated fault-weight bound, or a consensus fork.

Audit checkout: `8f6399e6648cf1abc3557792013e336de37bae3b`, branch
`verify/d28-correspondence`. Production sources and all previous formal artifacts
are unchanged. Source hashes are in `results/evidence-audit-source.log` and
`results/evidence-audit-source.sha256`. Source coordinates below refer to this
checkout; paths prefixed `src/` are under `tenderlink/`. The newer integrated
`ASSUMPTIONS.md`, `VALIDITY.md`, `PROOF_REVIEW.md`, `RETENTION.md` and
`HOST_AUDIT.md` were read to avoid treating their existing results as new work.

This was local source/model inspection plus unchanged-source guard checks and
small abstract Lean lemmas. No node, network, loopback service, database, real
key, cryptographic payload, or fork/equivocation reproduction was used. The
existing small-order-key test was read, not run or copied. This report does not
provide an operational reproduction.

## 1. Exact ingress trust boundaries

### 1.1 What an untrusted frame can and cannot claim

`Frame`, `Vote`, `Header` and `Group` have public typed fields
(`src/engine.rs:245–257,337–349,457–478`), so constructing them is not authentication.
The public `Engine::receive(frame, status, sink)` calls the full admission path
(`src/engine/core.rs:165–172,194–248`). `status` is a trusted host judgment, not a
signed property or a field decoded from the wire. The ordinary runtime passes
no status (`None`, #521; `src/engine/runtime/payload.rs`): the body is stored
`Invalid` and its install-time host check marked in flight. A direct library
caller that supplies `Valid` assumes the host-validity responsibility.

Wire decoding is structural only. Its first pass bounds group count, per-group
positions, total positions, and body length and consumes the entire byte record
(`src/engine/wire.rs:507–560,678–755`). The second pass preserves each group's
separate descriptor and `[start,end)` range; `with_frame` reconstructs those
exact slices (`:165–180,328–348,427–453`). It does **not** turn an unverified
wire group into a certificate. Public construction of a borrowed `Frame` also
cannot skip core validation.

At the core boundary, groups are at most `N+1`, each group's physical sparse or
dense storage is at most `N`, and all occupied positions including the outer
vote are at most `N+1` (`core.rs:223–228`). Even rejected groups consume that
input-position budget. Empty groups fail semantic group validation. Consequently
the accepted flattened sequence is no longer than the model's `N+1` bound;
this is not a claim about arbitrary container arithmetic or a whole decoder proof.

### 1.2 Verified outer: no externally injectable fast-path authority

`group_valid_with_outer` is a private method in the core implementation
(`core.rs:9`). Its only non-`None` call is `index_frame` (`:82–84`), after
`outer_ok` has been computed by current-height comparison and `Vote::verify`
(`:75–78`). The recovery wrapper calls it with `None` (`:3–4`). `outer_ok`,
`group_ok` and index scratch are private `Engine` fields
(`src/engine.rs:885–901`). `clear_rx` clears them before indexing and after receive
(`core.rs:65–78,211`). No public method accepts a `verified_outer: true` claim.

The reuse test compares the complete `Vote`, whose derived equality covers
content **and signature bytes** (`src/engine.rs:245–257`; `core.rs:18`). It does not
skip current height, duplicate-signer rejection, descriptor-kind matching, or
quorum/witness weight. A matching outer has already established the membership
bound needed by the later indexed weight access. In chain mode the apparently
unchecked member access in `Vote::verify` is preceded by the fallible
`chain::vote_bytes`, which performs `.members.get(signer)`
(`src/engine.rs:316–325`; `src/engine/chain.rs:17–34`).

This is an internal construction invariant worth maintaining and testing, not an
external consensus axiom. The caller may supply the raw outer vote, but cannot
supply the successful verification result. No public fast-path bypass was found.

### 1.3 Checked body: immutable hash work, not a vote or Valid certificate

`CheckedBody` and its constructor are scoped inside tenderlink; fields are private.
Construction checks size and configured body hash, stores config/height/ID, and
exposes only immutable bytes (`src/engine/checked_body.rs:25–59`). Runtime's private
`VerifiedBody` additionally checks canonical chain encoding
(`runtime/payload.rs:15–29`). `receive_checked_body` substitutes the token's
allocation for the frame's separate body slice and passes no status (#521)
(`core.rs:173–192`). Receive still verifies the proposal header, current height,
and token's config/height/ID match, then validates all evidence groups
(`:230–248`). The token is neither serialized nor used in recovery, where body
hashes are checked again (`core.rs:940–958`).

## 2. Signature scope, keys, group shape and distinct counting

| Item | Independently checked source fact |
|---|---|
| Native votes | Bytes bind a vote-domain tag, full config hash, domain, height, round, kind, signer index, and a tagged optional-ID digest. Nil does not alias a nonnil all-zero ID (`src/engine.rs:258–274`). Verification selects the configured key for that index (`:308–334`). |
| Chain PV/PC | Bytes bind raw public key, value, height, kind/round and the namespace; they do **not** bind tenderlink's config hash or index (`src/engine/chain.rs:17–34`; `librustzcash/zcash_primitives/src/bft.rs:1350–1383`; `tenderlink/src/lib.rs:2186–2198`). The checked 31-bit round domain and rejected nonnil zero ID preserve the nil/kind/round distinction. Config/weight interpretation remains host-authorized. |
| Headers | The signed digest binds config/domain, height, round, optional validRound, the full value ID and signer; verification checks the designated proposer and `validRound < round` (`src/engine.rs:350–402`). Identity also hashes signature bytes (`:404–409`). |
| Configuration | Positive weights, exact raw-byte key uniqueness, decodable verification keys, checked sum and checked `3*total` are enforced (`src/engine.rs:124–144`). Decodability is **not** a proof of key suitability; see section 6. |
| Whole groups | Every member must authenticate at current height, and no earlier occupied vote may name the same signer (`core.rs:9–22`). Sparse physical positions are not trusted signer identities. |
| Polka / Decision | Every member must have the specified round, nonnil ID and respectively PV / PC kind, then strict quorum weight is required (`core.rs:23–44`). Group descriptors are not signed, but cannot change these signed fields. |
| Timeout / Jump / Row | Timeout is same-round PC with arbitrary nil/nonnil IDs and quorum. Jump is records at or above the cut with strict witness weight. Row requires the specified non-Enter kind and round, but no threshold (`core.rs:30–46`). A Row is therefore a carrier, not an asserted certificate. |

A malformed group contributes **no** accepted records; a separately valid outer
or group can still contribute (`core.rs:49–61,74–101`). Duplicates across valid
groups are permitted, but `rx_weight` counts each signer once **per exact
(round, kind, optional ID) tuple** across accepted positions (`:107–138`). A
Byzantine signer may belong to two different tuple-support sets; collapsing it
once for the whole frame would incorrectly discard evidence. Repetition within
one tuple never multiplies its weight. Nil has its own tuple, not absent-row
semantics. All of this concerns admitted semantic evidence, not signature-scheme
unforgeability itself.

## 3. Retained rows, jumps and the small certificate interface

### 3.1 A sufficient row invariant

For every occupied current row `row[k][s]`, establish:

- the vote's signer is exactly column `s`, within the agreed roster;
- its height is the current height, round the current round, and kind exactly `k`;
- its semantic signed record belongs to the authenticated global history `H`.

This supplies distinct-signature counting: `row_weight` sums the signer carried
by each stored vote (`src/engine.rs:1151–1161`), so column alignment is essential.
A `Vec<Option<Vote>>` alone does not prove it. The source-level construction is:

1. Attach/round retirement/recovery clear volatile rows
   (`src/engine.rs:928–935,1101–1107,1441–1450`; `core.rs:1015–1016`).
2. Receive accepts only current-round non-Enter records and writes at the
   **authenticated content's signer index** (`core.rs:281–305`).
3. `insert_own` writes only the local column; materialization checks intent
   height/round/kind/signer and existing OWN equality before inserting
   (`src/engine.rs:1163–1202`). Recovery validates current OWN and reinserts it
   (`core.rs:1025–1042`; `recovery.rs:31–64`).
4. A round-changing `start` drops current rows before the incoming frame's later
   merge. Retained VC/ENTRY/PEND are different roles and are not silently promoted
   into current raw rows.

A full inductive proof must include intermediate signing/commit cuts and the
storage contract. The new Lean lemmas below prove the mathematical implication
once these source invariants are connected; they do not assume that every
well-parsed descriptor is a historically reachable state.

### 3.2 Replacement, own protection and jump ordering

Receive keeps an occupied conflicting column unless the **same incoming frame**
contains strict quorum support for its new tuple; equal content can replace
signature bytes without that support (`core.rs:297–305`). Retained older rows or
a historical VC are not consulted by `rx_weight`. Conversely, a kernel certificate
uses historical signed evidence and must not disappear when a row is replaced.
These are different notions of support.

Once current OWN exists, receive cannot replace that local PV/PC column
(`core.rs:289–291`). Even before that, receiving an alleged local signature is not
permission to create one: authenticity plus the single durable effective-key
history must explain its origin. This is where admission meets the already
separate signing-authority proof, rather than a reason to assume non-equivocation
as a property of the packet parser.

Jump runs **before** current-row merge (`core.rs:277–280`). It excludes self,
selects one best future record per signer, chooses the greatest strict-witness
cut, stages its distinct signer set, and calls `start` (`:405–453`). Tie order is
round, then phase, then nil/ID order. The later merge uses the resulting current
round. It does not accumulate future records from past frames. Jump certificates
may legitimately contain mixed kinds/rounds; current PV/PC rows may not.

For kernel agreement the jump's witness policy is stronger than necessary:
strictly increasing round entry that preserves lock and authority is already
allowed. Proving the exact packet-cut algorithm is useful implementation evidence,
but is not a new mathematical fault-bound premise for agreement.

`stage_selected` copies by signer into a free region, writes every row and then
its descriptor (`src/engine.rs:1371–1407`). Its row and group sources inherit the
above provenance; it does not independently reauthenticate every selected record.
Allocator/reference immutability and physical publication are separate retention/
durability duties, not implied by this copying loop.

## 4. Form A/B, exact slot identity, late VC and any-round DEC

### 4.1 The indispensable historical justification invariant

A current slot may support nonnil PV with an older claimed validRound only if
its `justified` latch denotes an authenticated same-ID polka at **that exact
older round**. Header signature validity is insufficient by itself.

- `Header::verify` supplies strict older round (`src/engine.rs:388–402`).
- Receive sets `justified` only for an accepted slot whose incoming complete,
  valid Polka descriptor matches `(header.valid_round, header.id)`
  (`core.rs:308–362`). Exact-header replay may preserve an existing latch;
  replacing with a different exact header first clears it. Equal body IDs alone
  do not transfer the latch.
- Local proposal construction copies the retained VC value, and checks the VC
  descriptor matches the claimed round/ID before publishing a justified slot
  (`src/engine.rs:1515–1536,1540–1602`). This uses the VC's established provenance.
- The PV branch itself does **not** recheck cryptography or strict older round;
  it checks Valid, the latch, and lock compatibility (`core.rs:644–665`).

Form B supplies a current-round polka, not the header's older claimed polka.
Since `valid_round < header.round`, that current polka cannot satisfy the
Form-A latch-setting equality. It may repair current PV rows, and after a nil PV
the node may legitimately nonnil-precommit on that current polka. A PC does not
require that its own preceding PV name the same value. This source behavior is
represented in the kernel and existing deterministic model tests.

The latch can outlive retention of the old polka bytes, especially after VC
advancement. Recovery verifies the referenced current records but cannot recreate
all discarded old polkas; scalar validation only requires a slot when `justified`
is true (`recovery.rs:15`; `core.rs:939–1013`). Thus the needed lemma is a
**causal reachable-state invariant** over monotone ghost history, preserved by
exact-slot reuse/replacement and crashes. It is neither an arbitrary-disk-image
acceptance theorem nor an extra trusted network guarantee.

### 4.2 Current polka and late VC are different from relocking

The `drive` polka branch requires a Valid current slot, same-ID current PV quorum,
and a not-yet-current VC (`core.rs:672–680`). Only `Step::Prevote` changes lock and
creates a nonnil PC intent (`:694–711`). At `Step::Precommit`, a late polka updates
VC/validRound but does not change the lock or request another PC. Nil PC does not
clear the lock (`:717–728`). An observer needs no member-signing projection.
The descriptor/physical-commit authorization bridge remains as described in
`CORRESPONDENCE.md`; an actual signature need not yet exist at the lock-intent cut.

### 4.3 Any-round DEC is certificate observation, not round entry

External DEC verifies the body/header and a complete exact Decision group for
the header's round/ID, with **no equality to the recipient's current round**
(`core.rs:230–267`). It pins the package or leaves an existing pending package
in place; a fresh same-ID Valid copy may resolve the retained one
(`:479–515`). Local current PC-row quorum similarly pins a Decision region
(`:595–615`). PEND must retain its original coupled header/body/PC certificate,
not be reinterpreted using the current round.

Decision is delayed until PEND status is Valid (`:585–593`), and publication is
checkpoint-fenced (`:570–578`). Recovery independently checks the PEND certificate
kind/round/ID against its header and requires Valid for a decided descriptor
(`:1004–1013`; `recovery.rs:137–141`). Pending availability is not yet host
finalization. Correct-certificate agreement comes from authentic history and the
kernel, not from comparing a newly arrived certificate's value with local PEND.

Callbacks require current height, exact header identity, and matching body
acquisition generation in live SLOT/PEND; since #521 only a Valid latch is
final, and a re-asked callback may turn Invalid into Valid (`validity_inner`). A
**fresh independently evaluated body copy** may resolve a same-ID retained
Invalid copy to Valid (`resolve_id`).
Those are deliberately distinct authorization paths.

## 5. Exact model coverage and undercoverage

### 5.1 Flattening is permissive for evidence admission

`engine.qnt:141–160` starts at the accepted-record boundary. Its list may contain
any authenticated sequence up to `N+1` positions, including repeated signers and
Byzantine conflicting tuples. `mergeVote` does tuple-specific distinct support
and own protection; `mergePacket` performs jump before merge (`:98–127`). Raw
group descriptors are erased only **after** core admission in the correspondence
relation. Wire decoding itself preserves them.

Model Form A requires matching historical-round tuple quorum in the accepted
packet, but does not require one physically complete Polka group (`:155–156`).
This is an **overapproximation** of Rust: an actually accepted Form-A group is
contained in the flattened packet, while some model packets do not correspond
to such a group. It cannot introduce an unauthenticated historical polka. Likewise
`receiveDecision` sees any existing matching historical PC certificate, rather
than only a freshly supplied group (`:240–248`); this is permissive for agreement.

Do not invert these facts into “all Rust paths are covered.” `arbitraryFrame`
explicitly supports only the supplied `N <= 4` instances (`:310–328`), signatures
are semantic records, header salt has two symbolic choices, and no physical
codec/recovery refinement is established.

### 5.2 Newly isolated status restrictions

**False Invalid is excluded:** `verdictOK` (`engine.qnt:60–61`) requires an Invalid
verdict to mean the value is objectively invalid. Rust's trusted host API has no
such check, and the minimal external-validity premise is only that **successful
Valid judgments are sound**. A false negative may delay or change nil voting;
it is not an agreement failure and need not violate that minimal premise.

A separately named permissive model can use:

```
status == 0 or status == 2 or (status == 1 and VALID.contains(value))
```

without changing the frozen original. Invalid only authorizes nil PV, not a
nonnil PC or decision, and does not erase lock. Since the existing model already
allows nondeterministic nil-PV timeout, this does not obviously add new semantic
vote authority. It does add meaningful retained-state coverage: an objectively
valid body may first be marked Invalid, then resolved by a fresh Valid copy.
No all-execution equivalence of these oracle models is asserted here.

**Same-ID propagation is incomplete:** Rust calls `resolve_id` before ordinary
header eligibility/replacement (`core.rs:272–275`), and it resolves all matching
SLOT/VC/PEND references (`:493–515`). A valid fresh copy whose old/future/different
header cannot replace the current slot can nevertheless validate that slot.
`engine.qnt:147–149` resolves PEND only before `mergeHeader`; a noncurrent header
leaves the current slot status unchanged. `receiveDecision:242–248` likewise
omits same-ID current-slot resolution. A later abstract `validate` action can
imitate some effects, but this is not an established source-level simulation of
the same call. (Since #521 an Invalid is no longer a latch.) The generic
retention model is separate evidence, not a fix to this action relation.

The coordinator is handling a **new** permissive-oracle wrapper/test artifact.
This report neither changes `engine.qnt`/`correspondence.qnt` nor retroactively
attributes its broader coverage to their historical runs.

### 5.3 Previously known call decomposition remains necessary

The source contains a post-`drive` timeout selector combining retained PCs and
accepted RX PCs for the then-current round (`core.rs:366–385,141–164`), whereas
`timeoutRound` uses retained rows (`engine.qnt:223–229`). Passing selector checks
alone does not prove either whole-call correspondence or a reachable difference.
A smaller candidate discharge is available from the source:

- If `drive` keeps the round, merging an accepted current-round PC fills an empty
  column or leaves it occupied; a protected current OWN column is already occupied
  in a reachable engine (`core.rs:281–305`; `src/engine.rs:1163–1202`). Thus RX adds
  no signer to retained-PC occupancy. Returning from `drive` with an expired PC
  timer rules out a retained-PC quorum (`core.rs:730–745`).
- If `drive` advances the round, `start` resets the timers. At a positive new
  round, any rearmed PC timer has positive duration because Config requires
  `inc_precommit > inc_prevote > 0` (`src/engine.rs:59–67,124–130,1434–1438`), and
  receive does not advance elapsed time. A height start at round zero preserves
  the already merged rows instead of clearing them (`:1446–1450`).

These facts suggest that the RX-only continuation is redundant on reachable
states. They have **not** been combined into a mechanical whole-call invariant
here; no reachable extra timeout transition is asserted. This distinguishes the
old correspondence obligation from the explicit status omissions in section 5.2.

A Rust receive may produce several sign/round events, whereas `correspondence.qnt`
monitors one detailed transition and explicitly permits at most one new correct
vote (`:49–60`). The monitor does not filter `fullStep`, but it does not execute
Rust. The status omissions **do change the admissible coverage claim**: the old
detailed model is not a global overapproximation of every Rust/API/callback
behavior. They do **not** invalidate its reported checks or the independent,
permissive agreement theorem. Rust-to-kernel legal continuation remains open.

## 6. Qualified key-lifecycle finding: registration is not roster sanitation

### 6.1 Enforced registration guards

The repository itself documents that its ZIP-215 verifier accepts small-order
public keys (`librustzcash/zcash_primitives/src/bft.rs:775–789`). This audit relies
on that source contract and inspected call path; it did not construct or test
such a key/signature. A successful `VerificationKey::try_from` is only decoding.

`FinalizerAddress::verify_at` combines the capability signature check with
small-order rejection **when FeaturenetUpgrade3 is active** (`bft.rs:896–907`).
Reward conversion has the corresponding height-aware authorizer
(`:1012–1021`). The gate uses network upgrade activation at the **PoW action/block
height**, not tenderlink's consensus round or BFT index
(`librustzcash/components/zcash_protocol/src/consensus.rs:403–410`). The pinned
default Testnet schedule activates FNU3 at **189,000** (`:524–528,587–589`);
configured networks can select another schedule. No live height was inspected.

The normal transaction verifier applies capability checks to target and retarget
source addresses, and the conversion authorizer (`zebra-consensus/src/transaction.rs:
1001–1033` under `zebra-crosslink/`). Both its quick path and block-local path
invoke the check (`:522,1117`). The state contextual check repeats target/from
verification at the block height (`zebra-state/src/service/check/delegation.rs:
186–201`); this avoids relying solely on an earlier mempool admission height.
Create/retarget/conversion target mapping is explicit in
`librustzcash/zcash_primitives/src/transaction/mod.rs:1802–1823,1876–1883`.
These are real enforced guards, not merely documentary premises.

### 6.2 What is not rechecked in the roster-to-vote path

The ordinary next-roster construction is:

1. Active bond amounts and nonzero reward banks are aggregated by **raw key bytes**
   in `zebra-state/src/service/finalized_state/zebra_db/delegation.rs:210–223`.
   Neither this function nor its finalized overlay path (`:406–475`) takes an
   upgrade height or tests key suitability. The nonfinalized path calls the same
   aggregator (`service/non_finalized_state/chain.rs:2247–2256`).
2. `stakes_at` maps the aggregate to roster members (`new_network/bft.rs:1732–1744`).
   `apply_decision` carries the previous roster on empty and derives the next
   one from the final snapshot (`:1664–1709`).
3. `tenderlink_roster_from_internal` excludes scheduled slashfork terminations,
   sorts by stake/key, and accumulates weight (`:930–958`). `roster_for_bft_height`
   takes the active prefix and establishes namespace/quorum rules (`:867–888`).
   There is no FNU3/small-order filtering in either function.
4. `host_tip_of` passes that roster to runtime (`:1593–1600`);
   `runtime::chain_config` copies active public keys/weights to `Config::crosslink`
   (`tenderlink/src/engine/runtime.rs:408–434`). Tenderlink's constructor rejects duplicate
   raw bytes, zero weights and decoding failures, not all unsuitable keys
   (`src/engine.rs:124–144`).
5. Core vote verification uses the configured key with the same signature scheme
   (`src/engine.rs:308–334`); the host certificate verifier ultimately calls the same
   signature contract after distinct-roster accounting
   (`zebra-state/src/new_network/bft.rs:905–928`). Neither is the height-aware
   staking-address guard.

**Consequence, with exact conditions:** if an unsuitable key has positive legacy
active-bond or reward-bank weight, survives other protocol rules/termination, and
lands inside the active prefix, merely activating FNU3 does not establish that
this roster key has exclusive unforgeable signing authority. New transactions
are screened, but existing aggregate entries are not automatically sanitized.
This is high-confidence source behavior. No such active legacy entry, deployed
exposure, quorum-weight violation, or conflicting certificate was established.
The existing historical certificate and trusted-checkpoint rules also cannot
be replaced by a registration check that applies only prospectively.

**Minimal premise and mitigation direction:** include every key whose accepted
signing evidence can be adversary-produced in the fault-weight accounting;
“its stake owner is honest” is insufficient. Alternatively establish, from an
authorized snapshot/migration, that all relevant roster keys meet the required
cryptographic ownership condition. For new chains, enforce suitable-key admission
from the initial authorized roster onward. For existing chains, any cleanup,
retirement, reward-bank treatment, or checkpoint must be consensus-coordinated;
a node-local unscheduled roster filter would itself change the agreed weights.
A defensive Config diagnostic/fail-closed check can expose unsuitable input but
is not by itself a historical chain-migration proof.

Raw-byte duplicate rejection prevents straightforward double counting of the same
encoded key. This audit does not prove canonical-key equivalence, proof of
possession for every roster source, or suitable-key unforgeability of the
cryptographic library. Those remain distinct from the row/group counting proof.

## 7. New checked bridge lemmas and exact observed checks

`evidence_audit.lean` is a standalone Std-only artifact over arbitrary signer/value
types and natural-number heights/rounds. It proves ten small theorems:

- empty rows, authenticated aligned overwrite, pruning, and history growth
  preserve the typed row invariant;
- a row quorum and a packet-tuple quorum imply a historical certificate;
- certificates and old-polka justification persist as authenticated history grows;
- exact-header latch carry or a fresh Form-A witness preserves justification;
- the nonnil PV choice predicate plus that historical/strict-older invariant
  implies the kernel's evidence guard.

The quorum interface requires **upward closure**, discharged by the weighted
mathematics elsewhere. It does not assume agreement, honest intersection,
non-equivocation, a specific roster size, a fixed number of values, or bounded
rounds. It deliberately proves overwrite preservation for *any* authenticated
replacement: packet support/own protection may restrict source behavior further.
No theorem states that the whole Rust engine satisfies these hypotheses. In
particular, concrete weight-to-distinct-set equality, authentication, row indexing,
exact-identity collision resistance, in-flight/durable reachability and phase-to-
previous-PV correspondence remain to connect.

**Observed PASS:** Lean 4.19.0 with `-t0 -j2`, 4 GiB virtual-address bound and the
shared memory/performance lock accepted all ten theorems. `#print axioms` reports
only `propext` or no axioms; no `sorryAx`, custom axiom or native oracle. Log:
`results/evidence-audit-lean.log`.

The existing, unchanged extraction programs were independently rerun to **new**
logs. Their exact bounded totals were:

| Check | Cases / result |
|---|---:|
| Strict threshold predicates | 2,215 PASS |
| PV choice/guard implication | 64,512 PASS; 1,824 admitted nonnil cases; 732 expected missing-premise negative controls |
| Nonnil-PC / late-VC branch | 77,760 PASS; 339 nonnil transitions and 339 late-VC no-relock transitions |
| Complete-group metadata guards | 1,049,760 PASS |
| Own/current-row guards | 288 PASS |
| Mixed-round jump selection | 607,500 PASS |
| Grouped-frame indexing/tuple support/jump/merge | 898,776 PASS; 883,634 include rejected groups, 33,232 jump |
| Timeout evidence selection | 62,208 PASS |

Logs: `results/evidence-audit-guards.log` and `results/evidence-audit-frames.log`.
These use unchanged Rust slices with explicit noncryptographic shims and finite
alphabets, **not** full-width exhaustive engine verification or a crypto test.
Three expected template visibility warnings appear in the frame log. There were
no failed compile/prover attempts in this audit. Previous failed-development logs
remain untouched and are not counted as these passes.

## 8. Small remaining Rust-to-kernel obligations

A direct refinement need not prove every packet-service optimization before it
can establish agreement. The minimal useful evidence interface is:

1. **Admission-to-history:** every accepted semantic record has the configured
   height/kind/round/value/key meaning and genuine correct-key provenance. Prove
   verifier/decoder/fast-path correspondence under an explicit suitable-key scope.
2. **Rows-to-certificates:** establish typed, signer-aligned, authenticated rows
   across all row writes/clears/recovery, then connect the actual weighted sums to
   the distinct signer predicate. The checked row bridge supplies the abstract
   implication; same-frame replacement support is not a substitute for it.
3. **Slot/VC/PEND provenance:** establish exact-header old-polka latch causality,
   authenticated same-round VC, and coupled PEND PC certificate/body references,
   preserving facts when bytes are retired. A successful descriptor parser alone
   does not establish this history.
4. **Authorization order/phase:** connect nonnil-PC intent plus lock publication
   to a legal kernel continuation with some preceding PV, and actual signatures
   to those committed authorizations. Late VC and nil PC must stutter on lock.
5. **Complete-call decomposition:** every intermediate drive/sign/jump/timeout
   event must be represented, not merely the final state of `receive`. Include
   fresh same-ID validity propagation and arbitrary false Invalid judgments.
6. **Final observation:** any emitted decision uses authenticated PEND PC evidence
   at its own certificate round; external validity additionally needs sound
   successful judgments for the exact body and authorized parent.

The external premises are agreed interpretation/weighted honest intersection,
authentic suitable-key evidence and stable value identity, durable nonrollbackable
single effective authority, and (for validity) successful-Valid soundness. No
reliable transport, delivery order, timer progress, honest proposer, or correctness
of Invalid judgments is required for the agreement interface. The source must
establish the local invariants above; labeling them all environmental axioms
would conceal the unfinished refinement work.

## Recheck commands

Run from repository root; every output path below is a new path, not a frozen log.

```sh
LOCK=/home/sam/.cache/serenum_release/memory-perf.lock
LEAN=/var/tmp/d28-unbounded-20261129/tenderlink/formal/results/unbounded-toolchain/lean-4.19.0-linux/bin/lean
flock -s -w 120 "$LOCK" timeout 600 sh -ec '
  ulimit -v 4194304
  "$1" -t0 -j2 tenderlink/formal/evidence_audit.lean
' sh "$LEAN"
flock -s -w 120 "$LOCK" timeout 180 sh -ec '
  ulimit -v 4194304
  RAYON_NUM_THREADS=2 python3 tenderlink/formal/correspondence_check.py
'
flock -s -w 120 "$LOCK" timeout 180 sh -ec '
  ulimit -v 4194304
  RAYON_NUM_THREADS=2 python3 tenderlink/formal/correspondence_frames.py
'
sha256sum -c tenderlink/formal/results/evidence-audit-source.sha256
```

Not run: Cargo/full node regression suite, cryptographic verifier tests, live
roster/key/database census, hardware crash tests, a new whole-Rust model checker,
or any exploitation/reproduction workflow. The coordinator's independent work
may supply additional evidence, but it is not silently counted here.
