# Tenderlink public API, continuation and retirement source audit

**Source-review result:** the bounded inventory contains **24 public `Engine`
methods**. The reviewed consensus mutators have an active/initialized guard and
terminal-error finishing discipline; no ordinary returned-error path was found
that lets this engine sign again after uncertain storage failure. The actual
`start` callers supply round zero only from pre-round height start, a checked
successor round, or a strictly larger jump. The retirement fence is distributed
through synchronous intent creation/materialization, not a guard inside `start`.
These are handwritten source-correspondence findings, **not a whole-program or
Rust refinement theorem**, and not a claim that arbitrary callers of the public
signing primitives are disciplined.

No production source was changed. This review did not run engine executions,
attack traces, Rust compilation/tests, cryptography, keys, databases, nodes,
network services, or physical persistence tests.

## Scope, pins and method

Source baseline: `e1ccfcd53`; audit checkout:
`929fe5a570b50b58bd366606bb891e09653f1460` on `verify/d28-public-api`.
The reviewed production files compare unchanged against that baseline.
`tenderlink/src/engine.rs` SHA-256:
`6f4327316b86f5080aa06d1d97b037a99550f527995abb8b834f632145cc276c`.
The scoped `results/public-api-audit-SHA256SUMS` pins all reviewed source,
this report, the checker and retained inventory/check log.

Paths below abbreviate `D = tenderlink/src/engine.rs`, and `C`, `R`, `G`, `T`,
`U`, `A`, `H`, `P` respectively mean `tenderlink/src/engine/{core,recovery,gossip,
runtime,durable,atomic,chain,runtime/payload}.rs`.

Review covered the complete `Engine` implementation blocks in D/C/R/G,
including private signing, round-entry, progression and export paths, plus the
relevant runtime and storage adapter paths. A scoped `git grep` confirms those
are the only `Engine` implementation blocks under this module, including its
bench/test sources. The source was read for control flow, not merely counted.
The companion `public_api_audit.py` records exact method ranges/hashes/calls and
checks the expected public names, sensitive caller sets and guard/wrapper tokens.
It is a **textual drift check**, not a parser/CFG or proof of dominance,
reachability, completeness across arbitrary future modules, panic freedom or
semantic correctness. Its balanced-brace extractor is trusted only for these
reviewed bodies. No result below is established just by a grep/token match.

Reproduce the neutral inventory (no compilation):

```sh
python3 tenderlink/formal/public_api_audit.py > /tmp/tenderlink-public-api-inventory.json
sha256sum -c tenderlink/formal/results/public-api-audit-SHA256SUMS
```

Observed: inventory/drift assertions **PASS**, 24 public methods;
`results/public-api-audit-inventory.json` records all reviewed methods, not only
public methods. `results/public-api-audit-check.log` records the source comparison,
implementation-block search, timestamp and caller-set summary.

## Complete public `Engine` entrypoint matrix

“Finish” means `finish` disables on `Storage | Corrupt | Exhausted` (D:1008–1013).
It does not imply a successful physical commit; that is the backend contract.

| Public method | Exact definition | Guard and terminal-error handling | Signing / export / mutation reach |
|---|---|---|---|
| `boot` | D:906–912 | Rejects existing descriptor with `Stale`; fallible sealing/attach; failure returns no engine. | Seals initial config; no vote/header signing or sink output. Empty-store truth is external. |
| `recover` | C:903–905 | Delegates to `recover_with_emission`. | Recovery may sign and replay immediately; not a passive constructor. |
| `recover_with_emission` | C:908–919 | `attach`; `recover_inner` starts with `check`; `e.finish(r)?` before returning engine. | Validates saved state, completes proposal/intents, replays and drives. Error returns no engine. |
| `init` | D:1014–1023; inner 1024–1100 | Inner first rejects inactive; lower/equal height returns `Ok(false)` without changing config; outer finish. | Higher trusted INIT seals config, clears bounded height state, optionally starts, drives and full-checkpoints before success. |
| `receive` | C:165–172; shared wrapper 194–213 | `receive_inner` checks first (221); wrapper clears RX on both outcomes and finish-wraps result. | Validates borrowed input, may install/pin, jump/start, drive/vote/sign, and export fenced output. Successful proposal receive additionally publication-fences (206–208). |
| `validity` | C:524–527; inner 528–552 | `check` first; height/header/generation match retained current or pending reference; outer finish. | Trusted validity result may resolve body and drive/sign. Stale completion cannot redelegate another retained generation. |
| `supply_proposal` | D:1488–1497; inner 1498–1539 | `check`; live proposal tag and no own current PV; outer finish. | Trusted Valid candidate prepares body/header intent, completes header, emits and drives/signs. |
| `elapse` | C:787–790; inner 863–902 | `check` first; outer finish. | Online countdown/grid writes, initial start, drive/vote and periodic fenced exports. |
| `serve` | G:285–293; inner 294–359 | `check` first; outer finish; publication fence after selecting a plan (305). | At most one retained complete frame; no signing/new consensus evidence. Peer status is only a targeting hint. |
| `checkpoint` | D:986–992 | Rejects inactive; maps every flush error to Storage; finish. May run before INIT. | Full staged-image fence. No direct signing/export. |
| `publication_checkpoint` | D:995–1001 | Rejects inactive; maps every barrier error to Storage; finish. May run before INIT. | Authority/publication fence; may omit validated countdown/grid-only dirt. |
| `set_emission` | D:942–944 | No active check or result. Never reactivates. | Changes volatile output format only; no store/sign/sink action. |
| `into_storage` | D:951–953 | Consumes engine, no flush; allowed after failure for extraction/recovery. | Returns **working**, possibly poisoned/uncommitted store, not committed snapshot. |
| `storage` | D:945–947 | Immutable view, not active-gated. | Can expose stored bodies/OWN via `Storage`; no signing or automatic fence. |
| `view` | D:954–956 | Returns optional descriptor, not active-gated. | Inspection includes inactive working state; not publication permission. |
| `prevotes` | D:957–959 | Immutable, not active-gated. | Volatile row exposure; no signing/fence. |
| `precommits` | D:960–962 | Immutable, not active-gated. | Same distinction as prevotes. |
| `body_tag` | C:517–523 | Pure accessor; assumes initialized descriptor and valid slot index. | Returns metadata only, not a validity verdict or signing capability. Arbitrary `SlotRef` is not checked here; bad index/pre-INIT use can panic. |
| `proposal_tag` | D:1474–1487 | Requires active, initialized, Propose, local proposer and no proposal intent. | Pure opportunity tag; `supply_inner` rechecks it and own PV. |
| `status` | G:111–129 | None before INIT/after failure. | Pure hint snapshot. Documentation explicitly requires caller publication fence before advertising buffered state. |
| `gap_for` | G:276–281 | Returns None when `check` fails. | Pure planning hint, no output or evidence creation. |
| `emission` | D:939–941 | Pure, no active check. | Volatile policy inspection. |
| `is_active` | D:963–965 | Pure. | Inspect poison state. |
| `local_index` | D:966–968 | Pure. | Local roster-membership index/observer status. |

Runtime-only `receive_checked_body` (C:176–193) routes through exactly the same
receive wrapper/finish. Its immutable hash token does not grant header,
certificate or validity authority; it supplies no status (#521: stored Invalid, check in flight) and replaces
the separate body slice. Runtime-only `elapse_coalesced` (C:796–799) finish-wraps
its checked inner path (801); it additionally requires Guided emission (802–804).
`drive` is `pub(super)` but the complete caller inventory below, including runtime
sources, finds no runtime bypass of the guarded wrappers.

## Private paths: actual callers and fences

### Signing and checkpoint paths

* **`vote`** is called only by `drive` (C:664,668,726): PV choice/nil and nil PC.
  It refuses PreRound/Decided; a current existing intent may not change ID
  (D:1205–1223). New intent is committed, immediately materialized, step advanced,
  then emitted (1224–1242). Existing intent is not blindly overwritten.
* **Nonnil PC** has a separate path: `drive` with a valid retained body and PV
  quorum stages its polka, then commits VC/valid-round and, only from Prevote,
  lock/same-round PC intent/Precommit step in **one descriptor** (C:672–708).
  It immediately calls `materialize(Precommit)` and emits (709–712). If already
  Precommit, a late polka updates VC but does not replace its existing PC intent
  or lock. This distinction matters for the lock-origin projection.
* **`materialize`** callers are `vote`, `start`, the nonnil-PC `drive` path and
  `recover_inner` (D:1233,1452; C:710,1027). Validator intent is checked for current
  height/round/kind/signer; ENTER must be nil. Current matching OWN is reused;
  mismatch is Corrupt. Otherwise **full checkpoint precedes `Vote::try_sign`**,
  then OWN write (D:1173–1203). Reuse relies on provenance of a previously valid
  OWN, not on a new signature invocation. Observers invoke no signer and instead
  publication-fence before returning.
* **`complete_proposal`** is called only by `supply_inner` and `recover_inner`
  (D:1536; C:1025). New header signing follows body/hash checks and **full
  checkpoint of the body and proposal intent** (D:1540–1572). Current own-header
  conflict rejects. Header/slot/status/generation/publication updates follow;
  publication fence at 1601 covers even Guided's no-proposal-output case.
* All `drive` callers are `init_inner`, `supply_inner`, `receive_inner`,
  `validity_inner`, both elapsed inner functions and `recover_inner`
  (D:1096,1538; C:261,366,403,551,805,855,865,893,1065). Each reaches drive only
  under the public guard/finish envelope or construction envelope above.
* `commit` and `commit_progress` are raw fallible store calls (D:1002–1007),
  not standalone poison wrappers. Their callers propagate `?` to these envelopes.
  No unchecked public direct store mutation method exists on `Engine`.
* `emit_vote`, complete/replay vote emission, proposal emission, periodic output,
  decision output and `serve` fence publication before `sink.send/decided/retry`
  (D:1246,1281,1349; C:571,749; G:305). Proposal acquisition also fences before
  `sink.acquire` (D:1465). Emission policy does not waive signing fences.

### Round start and the distributed retirement obligation

`start` itself checks finite round validity but **does not** compare old/new
round or full-fence the old image before clearing intents (D:1409–1445).
Calling it with arbitrary arguments is not proved safe. Actual callers are:

| Caller | Domain evidence |
|---|---|
| `init_inner` D:1093–1094 | Just constructed a higher-height round-zero PreRound descriptor; `tau == 0`. |
| `drive` C:618–620 | Step PreRound and exhausted height delay, hence height start at round zero. |
| `elapse_inner` C:890–891 / coalesced C:852–853 | Same PreRound/zero-delay height-start guard. Start switches out of PreRound synchronously. |
| `receive_inner` C:367–385 | Non-PreRound/non-Decided, expired active TPC plus quorum; checked `r + 1`. |
| `drive` C:733–742 | Expired TPC plus current PC quorum; checked `r + 1`. |
| `jump` C:405–452 | Selection excludes own signer and every round `<= current`; witness-weight cut chooses one of the retained strictly larger rounds. |

Thus no successful ordinary caller sends a same-height equal/lower round to
`start`. Round retirement retains lock/VC/pending, clears current intents and
proposal intent, clears volatile rows, and filters persistent OWN by current
height/round (D:1417–1453). Height INIT clears lock/VC/current resources only at a
strictly higher height (D:1034–1066) and full-checkpoints even with positive delay
or observer status (1097–1098). INIT agreement is trusted, not derived locally.

For a validator, every path that *creates* a current intent either completes the
immediate full signing fence or propagates failure before another entrypoint can
run: ENTER through `start`→`materialize`; PV/nil PC through `vote`→`materialize`;
nonnil PC through atomic lock/intent commit→`materialize`; proposal through
`supply_inner`→`complete_proposal`. An existing matching OWN can bypass a new full
fence only because that choice was already authorized. Storage/Corrupt/Exhausted
failure terminates activity; a later signer Invalid is **after** the full fence.
Consequently the reviewed ordinary return paths cannot retire a validator's
unfenced newly prepared PC intent while preserving its lock. This is the
source-level rationale for `ReadyToRetire` in
[DURABILITY_UNBOUNDED.md](DURABILITY_UNBOUNDED.md), not a mechanized equivalence.
The observer does not supply a voting-identity lock-origin theorem.

This argument assumes ordinary synchronous execution, valid initial/recovered
state and the Storage contract. It does not cover resuming an unwound panic,
unsafe reentrancy, concurrent interior mutation of a custom store, arbitrary
private `start` calls, or a host using copied keys outside the engine.

### Cross-kind phase: earlier PV authorization before PC

The agreement model's PC phase premise is not discharged by a durability model
that allows each kind independently. In the ordinary validator call graph here,
new nil PC is selected only in Step Prevote (C:717–726), and new nonnil PC intent
is created only when the captured step is Prevote (694–710). The live path enters
Prevote only after PV intent commit and `materialize(Prevote)` have passed their
full checkpoint (D:1232–1239). Intent slots are retained through later steps and
cleared together only at round/height retirement. Thus a reachable same-round PC
authorization has an **earlier irrevocable PV semantic authorization**; its ID
need not equal the PC ID. The needed fact is authority provenance, not merely a
current volatile PV row or current OWN signature bytes.

At a crash between PV full fence and OWN write, PV authority already exists even
if no PV signature bytes are loaded. Recovery first validates current OWN against
intent, materializes kinds in Enter/PV/PC order, then reconstructs steps from OWN
(C:1024–1042; R:31–65). A recovered new PC signing invocation uses the persisted
PC intent inherited from prior execution; materialization order does not by
itself prove that historical PC preparation had a prior PV. That stronger fact
comes from the original caller ordering and preservation of the current intents.

**Limit:** `validate_descriptor` does not independently check PC-implies-PV-intent
or recognize every reachable phase combination. Successful validation of an
arbitrarily fabricated internally coherent image is not a proof of the prior-PV
history. This phase bridge therefore requires honest recovery of a historically
reachable, nonrollback engine image. It is source-level correspondence under
that premise, not a new cross-kind theorem supplied by standalone durability.

## Error classification and continuation

`finish` retires on Storage, Corrupt and Exhausted; Inactive remains inactive.
Stale/Invalid/Config are not intrinsically terminal (D:1008–1013). That does not
mean every such error rolls back every earlier successful write/output in a
compound operation, nor that retrying guarantees progress.

* Incoming shape/header/body/DEC rejection returns Invalid (C:223–267);
  Valid -> Invalid validity is Invalid (`validity_inner`; since #521 Invalid -> Valid is accepted); oversized local candidate
  is Invalid (D:1512–1513); callback mismatch is Stale (C:530–539;
  D:1506–1507). These need not poison a healthy engine.
* Primitive signer Invalid is not classified terminal. Actual crosslink signer
  checks reject invalid IDs/ENTER form/key-index input (D:282–300), and header
  signing rejects invalid ID (375–385). Materialization invokes these only
  **after** a successful full fence, so this error is not an uncertain-storage
  continuation. No claim of liveness/retry completion after this error is made.
* A generic `Storage` must not report a partially applied/uncertain authority
  mutation as tolerated Invalid/Stale/Config. The trait requires failure to stop
  authority use (D:590–601); the generic engine alone cannot infer which
  third-party error class means I/O uncertainty.
* The supplied `DurableStore` routes actual staged mutation, encoding and backend
  replacement errors through `mutation_result`, poisons itself and maps them to
  Storage (U:225–233,254–271,285–318). `ready` refuses later mutation/barriers
  (217–223). Bounds/input preflight errors can return other variants **before**
  mutation (e.g. 364–380,449–454). All barrier errors are independently mapped to
  Storage by the engine. Dirty flags clear only after successful replacement.
* Recovery is discard/reopen, not retry of the working image: consume engine's
  `into_storage`, take adapter's `into_backend`, `open[_buffered]` to reload, then
  recover. The typed API does not prevent handing the extracted working store
  directly back to raw `recover`; documentation explicitly forbids treating it
  as a committed snapshot (D:948–950; U:7–9,211–214).

Runtime tolerates only Stale/Invalid (T:781–785; P:604–631). Storage, Corrupt,
Exhausted, Inactive and Config propagate out. The main loop's timer, checkpoint,
receive, scheduling/completion and exchange calls use `?` (T:1859–1893).
Checkpoint failure therefore returns before later draining collected events.
Already exported data from a prior successful barrier remains authorized; the
engine cannot retract it. No next successful signing operation from the same
uncertain working image was found under the supplied adapter.

## OWN metadata, recovery and context

Persistent OWN rows/header are not erased each round/height (D:770–792,
850–864). `current/own_current` compare height and round (1144–1150). This is
safe only with the monotone caller/retirement and honest complete-image
provenance above: “not current” is not an independently authenticated proof that
an arbitrary imported record lies in the past.

Before recovery materializes anything, it rebuilds config/hash, validates scalar
metadata/current OWN/current own-header, then retained header/body identities and
certificate signatures/digests/references (C:921–1014; R:6–143). Current OWN must
verify, have local signer and exactly match that kind's intent (R:31–65). A
nonnil PC intent must have matching current lock/valid round/VC/slot and proper
step (43–53). Current own-header conflict/orphan rejects (66–99). Old-height or
old-round OWN is ignored, not inserted into current rows; current rows are
reconstructed from current verified OWN (C:1015–1042). A decoded matching old
snapshot is not proof of freshness: there is no external anti-rollback counter.
The source checks are semantic consistency checks, not a theorem that every
crafted coherent image is reachable. Honest nonrollback loading remains vital.

Raw `recover[_with_emission]` accepts store/key/sink but no trusted chain tip or
historical-prefix witness. It may complete a saved proposal, invoke vote/header
signers, replay, and drive before returning (C:1024–1065). Raw callers must first
establish the saved height's **historically authorized** configuration and key
scope, not just validate checksums. `boot` likewise relies on genuinely empty
storage and cannot detect a deleted/hidden signer history. Raw `init` accepts
trusted higher height/config without an agreement certificate; it is not a
network-authorized context transition.

Integrated runtime supplies additional discipline:

* Opens a fresh committed buffered image; saved height ahead of reconstructed
  host height waits without attaching/signing (T:1686–1696,1762–1764,1796–1828).
* At equal saved/host height, explicitly rejects config mismatch
  (1766–1772). At the same live height, a changed host config rejects
  (1749–1756; completion fence 771–778).
* If saved height is lower, it can recover that saved context **before** INIT at
  the newer host height (1775–1791). This is not fresh authorization of the old
  height and is not itself a demonstrated defect: prior trusted INIT, honest
  nonrollback storage, common historical interpretation and lifetime-cumulative
  key/scope assumptions can preserve its legitimacy. This bounded runtime code
  does not independently query a historical prefix to re-authenticate that old
  roster/namespace; latest-config equality alone does not do that work.
* Trusted `read_tip`/acknowledged host successor supplies higher INIT; empty
  active roster does not authorize replacing old state (1723–1760,1832–1855).
  Completion checks observe a superseding tip before new callback-driven signing
  (707–735,758–779); old work is retired on higher-height transition (1849–1851).
* `Config::crosslink` explicitly delegates roster/order/namespace provenance to
  host agreed state (D:102–106). Chain PV/PC signatures do **not** bind the full
  tenderlink config hash (H:1–7). Historical consistency is therefore an external safety
  premise, not supplied by config hashing or an equality check at one height.

## Raw exposure versus integrated enforcement

Borrowed getters remain accessible after poison; user code could transmit their
bytes outside `Sink`. This does not invoke a signer, and `body_tag` is not
signing authority. Nonetheless publication is a caller responsibility, not an
automatic property of every public read. Runtime fences before host scheduling
and body-tag/copy/decision handoff (T:598–602,637–689), before pre-INIT evidence
export (1730–1743), before snapshots (1873–1886), and before network status,
retained evidence and payload attestations (1378–1383). Countdown-only bypass is
narrow: buffered `write_progress_descriptor` normalizes allowed countdown/grid
fields and compares the whole remaining descriptor; it preserves earlier
publication dirt (U:327–354). Signing always uses the full checkpoint, not this
publication optimization.

Public **non-Engine** `Vote::{sign,try_sign}` (D:276–307) and
`Header::{sign,try_sign}` (363–387) take a key directly and do not consult intent,
active state or durable storage. They are trusted low-level cryptographic
primitives, not a safe one-signer consensus API. Any theorem about guarded
`Engine` invocations must not quantify over arbitrary module-wide calls with
that key. `runtime::hello_packet` (T:788–799) signs a transport-session-domain
message, not a tenderlink vote. `chain::decision_fat_pointer` (H:37–49) exports already
accepted signatures and performs no new signing. Transport/body-attestation
cryptography and its domain separation are not proved by this audit.

## Ranked residual boundaries and mitigation directions

These are **contract/proof boundaries, not demonstrated vulnerabilities**. Rank
is importance to any broader safety claim, not an exploitability/severity score.

| Rank | Boundary and confidence | Reachability limit / defensive direction |
|---|---|---|
| 1 | Exclusive lifetime key/scope authority, stable historical context, no acknowledged rollback: **high confidence external premise**. | Not established by these local APIs. Saved-state legitimacy can come from trusted historical prefix plus prior INIT/nonrollback history. Bind backend to key/scope, enforce single owner and backup policy, preserve historical roster/namespace interpretation; avoid claiming latest-config equality proves history. |
| 2 | Arbitrary raw signing/store/caller behavior is outside engine guarantee: **high confidence API fact**. | Direct sign primitives and exported working stores bypass engine discipline by design. Keep primitives/key ownership behind one authority boundary; treat extracted stores as forensic/reopen inputs, never resumable committed images; normalize ambiguous custom-store errors to terminal classes. |
| 3 | Retirement fence is caller-composed, not checked locally by `start`: **high confidence source reasoning; not machine-checked refinement**. | Current caller inventory satisfies monotonic domains and synchronous intent fencing. Future private callers or panic recovery could invalidate it. Maintain explicit caller-domain/fence invariants or encode them in a typed/locally checked transition API; recheck this inventory when changing callers. |
| 4 | Publication from getters/tag construction is host-controlled: **high confidence API fact; integrated fences inspected**. | Raw getters can expose inactive/staged state and `body_tag` assumes a valid slot. Fence before export, use retained refs, and recheck returned tags at callback completion; do not equate metadata access with signature production. |
| 5 | Backend and model composition: **explicitly unverified here**. | Atomic all-ranges replacement, honest complete load, durability acknowledgements and physical persistence remain A:25–71 contracts. Finite source extraction, unbounded abstract durability, retention and agreement proofs do not themselves compose into a Rust proof. |

No whole-program agreement/fork claim, concrete exploit, or production fix follows
from these boundaries. The result closes the specified **source-review inventory
and ordinary returned-error/retirement caller-discipline gap** for the pinned
source, conditional on the stated contracts. Timer fairness, zero-time candidate
availability, delivery, progress after tolerated errors and exhaustion beyond
finite integer domains are liveness/availability questions, not additional safety
results established here. [SIGNING_ORDER.md](SIGNING_ORDER.md) remains a
reduced-interface Kani slice proof; this review does not relabel it as covering
`start`, every runtime path, physical storage or arbitrary executions.
