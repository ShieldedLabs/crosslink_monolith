# Crosslink ZIP and implementation coverage

This assessment compares the five draft ZIPs in the standalone Crosslink book
at [87a4b767](https://github.com/ShieldedLabs/crosslink_book/tree/87a4b76796040fd715adf45ddd28c2663038f9ba/src/zips)
with the [property registry](properties.toml), formal sources and Rust at
[0df8bf35](https://github.com/ShieldedLabs/crosslink_monolith/tree/0df8bf3591024f6674b0e071a217d35a48ca26be)
on `dev`. Draft line numbers refer to the standalone book unless labelled
otherwise. The scope includes normative sections and cross-cutting
synchronisation, wallet and resource guarantees. It includes design or rationale
where that text states a requirement, premise or claim worth tracking.

This is a source and existing-evidence assessment at those pins. Each row maps
a group of related clauses or records a gap or scope decision. An integrated
entry shows that the registry defines checks. An inspected test or model identifies
the scope of available evidence. The assessment checks provenance for the
published collection and draws on the existing scoped runs. A gap
may have unregistered evidence, a documented departure in the draft, an
implementation difference, or a design decision still to make.

## Follow-up completed on 27 December 2026

The selected M1–M3 batch completed ten bounded checks against the embedded
ZIPs and the implementation revisions recorded with each result. The original
inventory below retains its source pins and historical status. P-121 now has
an integrated scoped verification entry. The existing 43-suite publication
remains evidence for its recorded revision.

| Area | Completed check | Recorded scope and evidence |
|---|---|---|
| M1 | P-121 typed validation | Six verdicts around one snapshot arrival match the model, harness and probe. Recorder on, off and failed-open outcomes agree. [Checker and scope](consensus/tfc_validation/README.md). |
| M1 | ENTER recovery | Both retained and applied signed-checkpoint outcomes preserve the installed intent, recovered vote and proof across emission modes. [Signing fixture](../tenderlink/src/engine/tests/signing.rs), P-026-C09. |
| M1 | Staking pool gate | Transparent companions are refused at common transaction admission and cached block-context validation. This verifies an existing structural gate. [Transaction tests](../zebra-crosslink/zebra-consensus/src/transaction/tests.rs), FC-S019-C10. |
| M1 | Durable finality observation | A delayed subscriber reads the latest of two advances and the same marker after an abort and restart. Recorder-mode and trace controls pass. [Storage contract](fork_choice/traces/storage_contract.py), FC-S004-C04. |
| M2 | Decided-chain wire fields | Independently assembled 0x42 fields match compression and reconstruction, including repeated, new and changed-signature seats and malformed reuse controls. [Wire tests](../zebra-crosslink/zebra-state/src/new_network/bft_sync.rs). |
| M2 | Decided-chain receive boundary | Synthetic peers deliver trailing and truncated packets through NewNet. Neither partially advances the tip. The complete consecutive pair is accepted and survives restart. [Node fixtures](../zebra-crosslink/zebrad/tests/crosslink.rs). |
| M2 | Raw proposal boundary | Malformed bytes and an intrinsically invalid tail preserve the missing-request map. Canonical raw and typed inputs agree around snapshot arrival under supplied ledger and work premises. [Validator fixture](../zebra-crosslink/zebra-state/src/new_network/bft.rs), P-121-C05. |
| M3 | Native capacity and request/reply | Confirmed release leads through queued grant, native dispatch, authentication and one exact transport test-data request/reply. [Transport witness](../tenderlink/src/transport/capacity_dispatch_tests.rs). |
| M3 | Fixed-round repair | A replacement session reauthenticates, refreshes its status and resumes repair under the fixture schedule. [Runtime witness](../tenderlink/src/engine/runtime/catchup.rs), TL-L001. |
| M3 | Discovery provenance | Mixed endpoint reoffers preserve selected credit for the offered endpoint and supplied admission time, rejecting stale or mismatched credit. Authentication and admission receipts are caller inputs in this fixture. [Discovery regressions](../zebra-crosslink/peer-networking/src/discovery.rs). |

The corresponding registry entries identify the executable checks and source
artifacts. Each recorded run retains its tested revision, build inputs and any
working-tree changes. [Property registry](properties.toml)

Broader objective TFC validity, certificate ingress, full PoW verification and
arbitrary signing recovery remain open. Transport interoperability across
implementations, general fair service and moving-target catch-up still need
composed evidence. The staking result leaves other pool combinations and wallet
construction open. ZIP reconciliation, human review, deployment choices and the
release-wide verification refresh remain queued.

## Priorities at the original audit pin

| Consequence | Gap and next work | Dependency |
|---|---|---|
| Accepting an invalid TFC or stalling on a recoverable one | Add one objective TFC verdict test across an intrinsic header refusal and a missing-then-available snapshot. Keep the existing strict Linearity coverage. | Engineering work with current semantics. Canonical bytes and certificate ingress are separate slices. |
| Signing with retired state or making the wrong recovery choice | Check one round-jump ENTER with both failure outcomes for its signed checkpoint write. P-026 covers prevotes and precommits, and adjacent ENTER tests cover different cuts. | Engineering work with current persistence semantics. Stale backups, fully lost records and exclusive control require separate work. |
| Independent peers cannot exchange usable data | Compare the networking and Bounded Tendermint drafts with the deployed format and its activation. Start with decided-chain transport and finalizer identity. | Reconcile the two book copies and confirm the wire/version policy before asserting interoperability. |
| A node accepts a block under incompatible staking or slash-fork rules | Verify the staking pool gate and exact rule-set activation before expanding scoped ledger replay. | Review draft TODOs and distinguish protocol choices from implementation limits. |
| A node cannot safely catch up or a wallet overstates finality | Compose one fixed-target authenticated recovery under explicit service and signing premises. Reconcile WL4's freshness and readiness rule before testing schedules against it. | Availability, fair service and the WL4 threshold need explicit premises or decisions. |
| Individually checked components fail to make progress together | Show the assumptions on delivery, validation, overlap and snapshot availability can hold together. Measure service against arrivals before claiming moving-target progress. | Conditional until environmental premises are established. Keep local peer policy distinct from the wire contract. |

### Selected follow-up — objective TFC validity during snapshot recovery

The original selected follow-up was to extend the existing
`crosslink_missing_bft_snapshot_is_fetched_by_hash` scene at
the typed proposal boundary. Reuse one otherwise valid linked tail and one
withheld snapshot. Use the existing intrinsic header refusal test as the
control. Specify three expected outcomes independently of the implementation.

1. The valid tail defers with the exact missing snapshot identity while the node
   lacks the snapshot. When that snapshot arrives, the same tail passes without
   supplying its header bodies as blocks.
2. A tail with intrinsically invalid difficulty bits is refused before and
   after the snapshot arrives. Observe the by-hash request boundary before
   submitting the valid candidate so that request deduplication cannot hide a
   spurious request.
3. In the fixture's Regtest verification mode, use a distinct tail whose last
   header time fails median-time-past once the ancestry is known. Expect a
   defer while the snapshot is missing and a contextual refusal after arrival.

Compare harness verdicts, requested hash and observed fetches with ordered
objective validation trace rows. Retain one missing or misleading trace control.
The finish claim covers the chosen typed validation and request scene. Raw
canonical encoding, parent certificate ordering, certified decision ingress
and real PoW work remain separate obligations.
[ZIP validation rules](https://github.com/ShieldedLabs/crosslink_book/blob/87a4b76796040fd715adf45ddd28c2663038f9ba/src/zips/draft-shieldedlabs-crosslink-finality.md#L537-L606) · [Validator](../zebra-crosslink/zebra-state/src/new_network/bft.rs) · [Zebra fixtures](../zebra-crosslink/zebrad/tests/crosslink.rs)

## Review status and source alignment

The published collection at `80c0f8ca` contains 43 passing, stable reports
with 338 passing checks. All 43 report files match the publication manifest.
The checked-input fingerprint of the selected `dev` pin differs from that
collection's fingerprint. Under the current collection-level reuse policy,
all 43 reports remain historical. This comparison does not identify which
individual obligations a change invalidates. The later `fe66e088` recovered
Prevote and `0df8bf35` fresh dispatch results provide separate bounded evidence
at their recorded pins. [Published report files](https://github.com/ShieldedLabs/crosslink_fv_human_reviews/tree/7d2c00ea6e6079cb72fbee138df521c62dd8eee1a46b90befccd46fccf3dd67c/evidence) · [Verification guide](README.md)

The existing review loader marked all ten committed judgements stale at the
monolith pin. They comprise seven intent reviews and one each for ZIP wording,
formal specification and implementation correspondence. The historical records
contain two agreements, seven uncertain answers and one disagreement (P-068
intent). Every assessed area needs fresh review. Ask reviewers to assess the
four questions independently and preserve the historical records.
[Human review records](../reviews/human/README.md) · [Review loader](tools/human_review.py)

All five standalone drafts differ from the matching `dev` subtree text.
The numbered Bounded Tendermint rules are especially close. Twelve of thirteen
paragraphs match exactly. Rule 2 adds a periodic-repair condition to the resend
guidance in the subtree. Most notably, the subtree also describes compressed
decided-chain items and defers the finalizer hello encoding to the BFT ZIP.
Those differences change how the wire findings below should be interpreted.
The existing registry's relative `Draft ZIP` artifacts and human review
fingerprints refer to the subtree. Keep these links tied to their source
until the book revisions and affected reviews are deliberately reconciled.

## Requirement inventory

### Trailing Finality

[Pinned draft](https://github.com/ShieldedLabs/crosslink_book/blob/87a4b76796040fd715adf45ddd28c2663038f9ba/src/zips/draft-shieldedlabs-crosslink-finality.md)

| Lines and ZIP section | Registry and evidence | Remaining work or boundary |
|---|---|---|
| 15–110 Terminology, 111–176 Abstract, Motivation and Privacy Implications | Shared definitions in `Finality.tla`, `Citation.tla`, `Roster.tla` | Introductory and explanatory material. Track operational requirements below. The privacy discussion gives no separately defined test criterion. |
| 177–241 Requirements, Non-requirements and Overview | FC-S001/004/015/016/019/020, P-006/016–021 and corresponding rows below | Top-level requirement on one PoW identity with an external pointer has a draft-vs-current format gap. Quantum-resistance remains a protocol and threat-model premise. Continued PoW under BFT stall has bounded evidence only. |
| 242–345 Model and assumptions, The proof-of-work subprotocol, The BFT subprotocol, Security properties | FC-S001/003/009/015/016/018, TL-A001, P-005/006/008/081. `Agreement.tla`, `Finality.tla`, `tenderlink/formal/composition_unbounded.lean` | Keep PoW Prefix Agreement and BFT Final Agreement as separate sufficient premises. Long-term key secrecy and authenticated transport are premises. Record the L1 safety hazard and its history across restart. Existing L1 replay explicitly excludes hazard reporting. |
| 346–415 Trailing finality certificates, Encoding of a trailing finality certificate | FC-S008/015/021 and P-075, partial. FC-S021 covers the predecessor history commitment. Rust `BftRunner::validate_with_hash` and Zebra TFC version/ancestry scenarios. | Add a distinct objective TFC acceptance obligation. Cover canonical bytes, size and allocation bounds, version monotonicity, representable height, header count and linkage, and exact slash/rotation fields. Hash context, v3 rotation encoding and proposer selection await decisions. |
| 416–446 Snapshots and confirmation depth | FC-S006/008/015 and P-087. Snapshot from first header's parent is sampled against node decision state. | Demonstrate full Tail Confirmation rules independently, including PoW difficulty and median-time-past, and preserve the difference between proposer depth and objective validity. Mainnet sigma is open. |
| 447–536 Finalizer keys and signatures | P-008/016–020/026/093, FC-S019. `Roster.tla` and roster probe sample across a rotation on heights 30/31. | Keep fixture rotation evidence separate from draft dual hot-signature/cold-key encoding, rotation authorisation and persistence, historical verification and bootstrap rules. Several exact encodings and key lifetime remain design questions. |
| 537–606 Validity of trailing finality certificates | FC-S015 covers strict Linearity with first-genesis-child exception. FC-S006 and P-003/043–045 sample host acceptance and lack-of-data paths. FC-S021 covers parent commitment, assuming signature validation. | Check Chain, Version, Tail Confirmation, rotations, slash schedule and canonical Encoding together. Distinguish early invalid bytes, missing immutable context and final outcomes. Include equal, predecessor and side-branch snapshots and genesis. Rust already rejects equal snapshots after BFT height 1 in `zebra-crosslink/zebra-state/src/new_network/bft.rs:2234`. FC-S015-C02 exercises repeats. The book's reference implementation TODO at line 1538 is stale against this pin. |
| 607–639 Voting on trailing finality certificates, Honest proposal | FC-S006 `DecisionOnly`, `FreshConstruction`, `ValueVote`; TL-S003/004/006/007/008/012, P-043–045/085/087. | Test all value voting/adoption sites and the separation from external decision acceptance under changing best chain and missing data. Bounded traces cannot establish that a proposer finds a strictly extending eligible snapshot eventually. |
| 640–704 Block format, Fat pointer | TL-S012, TL-V001, P-010/016/017, FC-S019/021 and P-109. `Voting.tla`, `Roster.tla::EmptyCertificate`. | Distinguish genesis-only zero-stake acceptance, signer order/uniqueness, roster/key binding, active format, proposed signer-position encoding and alternate valid certificates. The draft identifies the zero-stake Rust helper gap (#547), separate from peer decision admission. It remains deferred. |
| 705–785 Block header encoding, proposed history commitment, Block commitments and Block hashes | FC-S020 audit of exact block-to-citation identity and FC-S021 node/model history roots. `Citation.tla` and `PointerHistory.tla`. | Distinguish current and proposed encoding and upgrade gating, exact serialized location, standalone PoW hash, and two history commitments. Activation, proof openings, #550 and base personalization strings are open. Separate current-dev behavior from stale prose at reference-implementation line 1532. |
| 786–834 Validity of proof-of-work blocks, Determinability | FC-S014/020/021, P-088/089, slash TF4. FC-S020 samples admissions and cited snapshots, and unavailable-reference cases are bounded model inputs. | Add explicit mapping for Activation, Valid Context, Extension, Last Final Snapshot and slash activation, with separately observable invalid/deferred/retried paths. Check verification ordering, resource limits and the SHOULD about latest eligible citations. |
| 835–909 Fork choice, Notation, Best chain and Local finality | F1 FC-S001, F2 FC-S002, L1 FC-S003, L2 FC-S004, L3 FC-S005, L4 FC-S013. | F2 eligibility, selected tip and valid citation are assumptions in several checks. Durable L2 requires synced-write evidence, and the process-only diagnostic cannot establish it. L1 hazard records and cross-update observation gaps remain. |
| 910–935 Worked example, Order of observation | FC-S001/002/003/016/017; examples of F1/F2/L1 under different inputs | Examples illustrate specified behavior. Include admissible intermediate states and exact replay ordering when making a separate implementation claim. |
| 936–956 Linearity and proof-of-work reorganizations | R1 FC-S012, with F1/B1/B2/L1 mapped below and above; scoped branch feedback in FC-S006 | Verify all vote, proposal and fetch boundaries after reorg. Eventual return from an incompatible branch depends on service and eligibility. |
| 957–999 Conflicting trailing finality certificates | C1 FC-S014, C2 FC-S017, C3 FC-S016, C4 FC-S015. `formal/fork_choice/traces/AgreementReplay.tla` for C3. TL-V001 and P-093 cover related equivocation evidence | C1 has only model/synthetic replay with two locally known BFT branches. C2 requires the same selected tip and resolved snapshot. C3 assumes PoW Prefix Agreement. C4 establishes snapshot order rather than complete TFC validity. Named-fork selection, acceptance and resource limits remain #537/design. |
| 1000–1041 BFT finality | B1 FC-S008, B2 FC-S009, B3 FC-S010, B4 FC-S011; SYNC-S001, P-088–090. `formal/fork_choice/README.md` has bounded stop, recovery-hold and closed-signing/handoff evidence. | B3 witnesses retention and retrieval start, leaving eventual availability and bond contents open. B4 scope includes pinned restart evidence and simulated marker failures, with trace assumptions and no guarantee about delivery after an earlier handoff. ZIP reference-implementation text at line 1536 needs freshness review against this code. |
| 1042–1064 Ledger state | S1 FC-S018, S2 FC-S019; P-016–020/115/116, `Roster.tla`, `Staking.tla`, `Rewards.tla`. | S2 output checks cannot detect an unused fin read. Expand frozen roster, competing snapshots and validation failure bounds where needed. |
| 1065–1108 Wallets and light clients, Finality for wallets, What a final block promises | WL1–WL4 P-117–120; FC-S018. `Wallet.tla`; scoped serial HTTP and branch-switch witnesses. | Unified coherent fields and notifications need end-to-end evidence. WL4 draft uses fin timestamp and a SHOULD; P-120 records agreed best-tip freshness, readiness lifecycle and stronger requirement. Reconcile wording and model after deciding threshold. |
| 1109–1134 Light client protocol | FC-S020/021 and P-119 are related. SYNC-S001 is full-node recovery with a trusted prefix. | Add separate independently verified TFC certification obligation, restating server trust without a roster/hot-key commitment. Keep local finality as a server report. |
| 1135–1216 Activation stages, BFT genesis, Parameters | L3 FC-S005, FC-S014/019/020/021, TL-S000, P-017/018 and SYNC-S001. | Test h0/h1/h2 inequalities, selected-chain reorg at h2, exact genesis/header and schedule derivation, bootstrap/empty roster and reindex equivalence. Mainnet numerical values and bootstrap encoding await design. |
| 1217–1230 Changes to ZIP 244, Changes to the Zcash Protocol Specification, Applicability | FC-S020/021 relate to replacement text | Replacement text is explicitly TODO. Track network applicability and upgrade mapping when adopting it. |
| 1231–1499 Rationale and Security argument | PoW route FC-S016, BFT route FC-S009/015 with TL-A001/P-006, BFT growth P-081–087, local finality FC-L001/092 | ZIP gives safety arguments for both sufficient alternatives. Book liveness remains an outline. Compose strict snapshot growth, voting availability, losses/restarts, timely mining/citation and common quantitative premises. |
| 1501–1557 Deployment, Reference implementation, Open issues | FC-S005/021 for narrow activation evidence, SYNC-S001 and P-021/090 for restoration trust | Network upgrade assignment, old-node behavior validation, trust-from-nothing (#542), light commitments and known format gaps. Review reference implementation TODOs against pinned Rust before treating any as current gaps. |

### Bounded Tendermint

[Pinned draft](https://github.com/ShieldedLabs/crosslink_book/blob/87a4b76796040fd715adf45ddd28c2663038f9ba/src/zips/draft-shieldedlabs-crosslink-bounded-tendermint.md)

| ZIP section | Requirement | Registry and evidence | Gap or disposition |
|---|---|---|---|
| Terminology, 31–89 | Stake by snapshot; round range, nil and zero-hash encoding, strict weighted quorum and witness, distinct signers, certificates, locks and entry votes | TL-V001, TL-S011, TL-A001, P-010–018, P-032/033/053/075; `Voting.tla`, `WEIGHTED_ARITHMETIC.md`, `MACHINE_ARITHMETIC.md`, `engine.rs` | TL-V001/S011 assume authentic, distinct roster identities. Track byte-domain, roster and certificate claims separately. |
| Requirements, 142–154 | Fixed-height safety below one-third faulty weight, partial-synchrony liveness, checkable decisions, non-equivocation across restart, local clocks and catch-up | TL-A001, TL-S012, TL-L001, TL-S011, P-026, P-081–090 | TL-A001 evidence conditional on correct roster, votes and legal honest steps. TL-L001 covers a fixed target. Moving rounds and composed termination remain open. Decision from a certificate also needs the TFC and prior validation context under Decisions. Designers should clarify whether the requirement refers specifically to verifying the certificate. |
| Non-requirements, 157–165 | Excludes transaction order, high-fault regime, privacy, general proposer fairness and automatic punishment | PoW/finality and slash-forks scope | Explicit exclusions. Preserve faulty-weight premise and avoid reading a liveness or security guarantee into these exclusions. |
| Overview, 170–187 and Notation and state, 189–219 | Genesis at height zero, serial height activation, empty-roster stall, active-round counters, retained lock and earlier decisions | TL-S000/TL-S001, TL-S011, TL-V001, P-016–021, P-072 and SYNC-S001; `Timing.tla`, `Voting.tla`, `engine.rs` | Genesis/initial state, roster ordering and empty roster require host correspondence. Resolve apparent scope of the nonempty notation premise versus the empty-roster rule. |
| Proposer selection, 221–228 | One order of all seats per height, drawn by stake and repeated every n rounds | TL-S002, P-022/083; `Choices.tla::Proposer`, `engine.rs::Config::proposer` | The models take the order as an input. The Rust fuzzer in `engine/tests/rotation.rs` checks the draw. Compose turn availability with liveness premises. |
| Messages/Votes, 230–250 | Height/round/kind/value binding, namespace and zero/null separation | P-017/046/075, TL-V001, TL-S012, P-026; `engine.rs::Vote`, `wire.rs` | Voting checks begin after authentication. Scope legacy Ed25519 separately from current tagged signatures and the explicit PQ TODO. |
| Messages/Proposals, 252–295 | Verify proposer, canonical bounded TFC, past valid round with certificate, first accepted header and conditional replacement; commitment of shared context | TL-S002/3/4/7/12, TL-V001, P-022–024/046/047/078/108; `Choices.tla`, `engine.rs::Header`, P-108 vote and decision witnesses | Rule 2 checks local choice and publication intent. It assumes valid host-built body. Need whole ingress/round/roster/size/canonical bytes correspondence, including header replacement versus pending validation. Tags and PQ bytes have explicit TODOs. |
| Messages/Round entry votes, 297–317 | Every entered round including zero, enter vote only for jump, SHOULD serve justifying certificate | TL-S001/TL-S011, P-053/089; `Timing.tla`, `Voting.tla` | TL-S001 verifies selected entry/clock outcomes. P-026 explicitly excludes ENTER. Certificate served and received over transport and exact ENTER signing recovery absent from these results. PQ format remains a TODO. |
| Messages/Wire encoding, 319–376 | Versioned parser rejects malformed records atomically; group and signer bounds; decision payload and repair frame; monotone status, hint as distinct from evidence | P-046/047/051/076/082/088/089, TL-S011/TL-S012/TL-L001, NET-R001; `wire.rs::decode_status/decode_frame` | Book L323 version 1 vs Rust `wire.rs:35` version 2, and fixed L328/L339 vote/header sizes vs tagged signatures/co-signatures. Rust also has outlined/body tags. L376/L718 mark draft/PQ gaps. Derive known-answer correspondence after format and activation choices have owners. |
| Validity and the voting rule, 378–400 | Retryable invalid until terminal valid, immediate nil on first propose invalid, first-request timers, recheck local vote gate per action, late validity, exact accepted value | TL-S003/4/6/7/8/12, FC-S006/10/11, P-003/040–045/078/108; `Choices.tla`, `PERMISSIVE_VALIDITY.md`, P-108 validation and decision tests | Cover retry and reorg while validation is in flight, including new signed headers for the same body and separate local gate treatment of decisions. Distinguish host facts from engines taking supplied results. |
| Rounds and steps, 402–466 | Rules 0–12 and transition precedence | Rules 0–12 map bijectively to TL-S000–TL-S012. TL-V001 covers counting. See rule crosswalk below. | Integrated rule coverage means each numbered step has evidence. Combinations and crash/restart seams remain bounded by individual test schedules. |
| Timeouts, 468–476 | Online time, linear timeout growth, strict increment ordering, discard passed timers | TL-S001/5/6/8/9/10 and P-057/058/075/108; `Timing.tla`, `engine.rs::Timeouts::at`, recovered Prevote expiry fixture | Extend the selected Prevote expiry result to the other timers and to elapsed-time and round boundaries. Qualify “without bound” against finite round domain and Rust checked arithmetic. Mainnet values are TODO. |
| Liveness over a lossy network, 478–483 | Identical bytes on periodic resend until round exit, late decision delivery | TL-L001, P-062/081–089/091, P-107/108; `tests/signing.rs` periodic and targeted replays, `runtime/catchup.rs` | Selected one-signer retransmissions and guided endpoint schedules leave decision dissemination, fair service, useful delivery and moving target open. Compare richer Guided repair prose in the pinned monolith subtree at L499–522 under separate adoption decisions. |
| Decisions, 485–503 | Any-round decision or observer admission, retry invalid and bypass local voting gate, reset state, bounded roster-ordered pointer with flexible quorum | TL-S012/TL-A001, FC-S021, P-003/010/041–045/090/108; `Agreement.tla`, `Choices.tla`, `tests/refinement_decision.rs` | Tests cover weighted accept/reject/defer and selected recovery callback. Check live observer across rosters and ZIP cert encoding separately. Distinct quorum encodings for one TFC belong to pointer coverage. |
| Equivocation, 505–516 | Identify conflicting votes/proposals, check evidence from roster/namespace, first counted vote changes only with same-frame quorum, never overwrite own vote | TL-V001, TL-S011, P-046/047/071/093; `Voting.tla::VoteTable`, `EVIDENCE_AUDIT.md` | TL-V001 covers scoped vote count, after admission. Evidence based on proposals and its passage to consumers needs independent coverage. Slash fork adjudication belongs to Slash Forks. |
| Persistence before signing, 518–533 | Persist intent, state and signature in order, resume same choice and bytes, never sign retired state, exclusively control key, hold signing after lost records | P-026 and P-059–065, P-066/067/068/069/070/109, SYNC-S001, P-090; `Signing.tla`, `tests/signing.rs::signing_recovery_boundaries`, `signing_image.rs`, `chain_prefix.rs::hold_signing_for` and process-restart integration scenes | P-026 covers 105 scoped histories with one signer, fixed roster, simulated atomic backend, and excludes ENTER and proposals. Exclusive authority and old valid backup rollback remain open. Partial-record hold has adjacent Zebra process fixtures and fixed-prefix evidence but no verified requirement-level correspondence found for exact high-water and release rule. Full record loss is a design TODO. |
| Finalizer discovery and connections, 535–563 | Learn finalizer identity from established sessions, verify hello and roster, choose minimum handshake, ignore unproved peers, reconnect/resend | NET-S002, P-046/076/082/091, NET-S001 and NET-L001; `runtime.rs::hello_packet_at/verify_hello`, `crossed_dials_select_the_same_session_in_either_hello_order`, `hello_admission_requires_a_distinct_remote_identity_and_current_session` | Runtime uses identity + tagged hot key and binds identity with the handshake. Book L544–551 gives a fixed key-only Ed25519 hello. Keep version/format TODO, separate loopback handshake source checks from authenticated useful-service guarantees. |
| Values per network and Bounded state, 565–579, Applicability 581–584 | Fixed per-network size/timeouts/rho/roster and bounded resource use | TL-S001/5/6/8/9/10, P-072/075/076; `runtime.rs::DEFAULT_TIMEOUTS`, `Retention.tla` | Six timeout defaults match source. Confirm deployment configuration for full parameter table. Draft leaves all Mainnet values and normative state bounds open. P-072/TL-V001 establish selected pool/tally bounds only. |
| Deployment, 700–711 | Activate with Crosslink and common roster/namespace/round commitment | FC-S005, TL-S000, P-016–021, cross-ZIP links to finality, staking, slash forks and network | Shared context remains a premise at local agreement checks. Verify per-network activation wiring and rollout after the named upgrade and wire-version design are settled. |

#### Numbered rule crosswalk

| Lines | Rule and property | Evidence and limit |
|---|---|---|
| 411–412 | 0, TL-S000 | `Timing.tla` and Zebra height/roster traces. Needs host restoration and genuine previous decision as context. |
| 414–416 | 1, TL-S001 | Round-entry state and timeout probes. Keep delayed authority and other restore schedules open. |
| 418–423 | 2, TL-S002 | `Choices.tla`, bounded choice and publication witness. Does not prove honest proposer builds a TFC or delivers it. |
| 425–428 | 3, TL-S003 | Fresh value/nil/wait, independently checked local vote conditions. Host uses separate validity and local vote rule. |
| 430–434 | 4, TL-S004 | Certified choice and old-lock comparison. L720 explicitly flags the early nil case before certificate arrival. |
| 436–437 | 5, TL-S005 | Strict quorum arms once as a per-step timer; bounded timers. |
| 439–440 | 6, TL-S006 | Both timeout paths with no completed first answer, time to event and immediate nil choice. |
| 442–447 | 7, TL-S007 | Ordered lock, intent, persistence and signing effects in scoped P-108 schedules; late polka preserves prior lock. |
| 449–450 | 8, TL-S008 | Nil quorum or elapsed timer. Recovered Prevote fixture checks one reopened countdown and one durable signed nil precommit. |
| 452 | 9, TL-S009 | Strict any-precommit quorum arming. Mixed and interleaved scenarios beyond selected checks remain open. |
| 454–455 | 10, TL-S010 | Timer expiry plus qualifying quorum yields strict next round. Guided catch-up fixture also checks predecessor evidence. |
| 457–462 | 11, TL-S011 | Weighted greatest frame-local jump, excludes receiver and deduplicates signers. Replay assumes admission. |
| 464 | 12, TL-S012 | `Choices.tla`, integration and P-108 observer decision tests for weighted admission and host callback. |

Abstract, motivation, rationale, references and credits explain the protocol. Their factual and proof claims can inform review. Reference implementation and Open issues identify explicit engineering and design gaps. Privacy Implications L130–141 overlaps discovery exposure and relay guidance rather than creating a separate privacy guarantee.

### Staking

[Pinned draft](https://github.com/ShieldedLabs/crosslink_book/blob/87a4b76796040fd715adf45ddd28c2663038f9ba/src/zips/draft-shieldedlabs-crosslink-staking.md)

Staking has bounded evidence for branch-relative validation and rewards,
especially under FC-S019. Its other rules also cover transaction encodings,
wallet construction and deployment choices. Those need separate evidence.
[Aim and requirements](https://github.com/ShieldedLabs/crosslink_book/blob/87a4b76796040fd715adf45ddd28c2663038f9ba/src/zips/draft-shieldedlabs-crosslink-staking.md#L174-L204)

| Draft section | Registry and evidence at the pin | Gap |
|---|---|---|
| Finalizers, voting and rewards rosters (207–326) | FC-S019-C03/C07/C09 and P-016–020. [Roster.tla](consensus/spec/Roster.tla), [roster checks](consensus/s2_roster/check.py) and frozen/live evidence including selected hot-key rotation. C04 checks rewards rosters at the post-action state. | Keep voting and rewards rosters distinct. Cover bootstrap, empty roster, exclusions and rotation through genuine branch/restart compositions. PQ address representation remains an explicit draft TODO. |
| Delegation bonds, states and keys (327–414) | FC-S019-C05 replays selected state transitions and checks ledger history. [Staking.tla](consensus/spec/Staking.tla) and [contextual validator](../zebra-crosslink/zebra-state/src/service/check/bond.rs). | No dedicated claim for bond-key derivation, address bytes, wallet restoration or all amount/state boundaries. Derivation choice is open in the ZIP. |
| Staking actions, create, retarget, unbond, withdraw and convert (415–562) | FC-S019-C05 exercises all five action kinds. The checker reconstructs predecessor identity and compares accepts/refusals, including the same retarget on two parents and a conversion that moves from refusal to acceptance after a credit. [Ledger checks](consensus/s2_ledger/check.py). | Signature verdicts are production premises for replay. Need dedicated checks of full acceptance rules and exact signed-input mapping across implementations. |
| Transaction encoding, digests and amendments to ZIP 244 and the Zcash Protocol Specification (563–665, 1074–1081) | FC-S019 is contextual ledger evidence. | No independent end-to-end conformance vector identified for the staking transaction leaf, all digest domains, and pool accounting across implementation boundaries. Amendment text and PQ encodings remain draft TODOs. |
| Calendar, parent-chain withdrawal, boundaries, sequences and rearrangement (666–762) | FC-S019-C05/C06 and P-116. The WD5 fixture compares absent, equal and strictly greater candidate heights and observes the same withdrawal on distinct branches. The slash-window model supplies bounded calendar evidence. [Withdrawal replay](consensus/s2_ledger/traces/WithdrawalReplay.tla). | Additional sequence and activation/calendar/reorganization compositions remain open. Preserve the distinction between candidate on the parent branch and node-local finality. |
| Fees (763–773) | No dedicated registry property found for staking logical actions or the fee interaction with the rest of a transaction. | The ZIP records a wallet/node difference (#481) and leaves a minimum fee decision open (#515). Any tests should pin the agreed rule first. |
| Rewards, ordering, issuance, allocations, lockboxes, accounting (774–1005) | FC-S019-C04. [Rewards.tla](consensus/spec/Rewards.tla) and [ledger replay](consensus/s2_ledger/check.py) cover selected activation, stalled finality, the commission split, the share pool's bounds on what observed values show (no value created, pools derived from and covering their holders, no holder losing in a payout, commission only to the rewards roster, each bond's gain within rounding of its share), and the reward-roster cutoff. | Each holder's hidden fraction and the exact share arithmetic are left to the crate's tests (`bond-accel`); a bond reading 0 zatoshis may hold nothing, so a reward moved from it is unseen. The NSM's gain per block is bounded only through the pools. Full activation/digest/coinbase composition is open. |
| Slashing and exposure (1006–1024) | P-115, P-116 and FC-S019-C05/C06 cover selected burns, withdrawal order and balance preservation. [Slashing.tla](consensus/spec/Slashing.tla). | Slash-fork declaration, adoption, proof binding and exclusions have their own requirements. See the Slash Forks assessment. |
| Staking from wallets, pools, behaviour and node reads (1025–1073) | P-117–120 concern finality observation. FC-S019 checks some ledger readouts but supplies no wallet construction/restoration claim. | The draft records an unenforced Ironwood-only rule (#136) and inconsistent acceptance of unsigned finalizer addresses (#440). Bond restore, state across reorg and RPC encoding need separate coverage. |
| Applicability, rationale, deployment and implementation TODOs (1082–1304) | Activation in FC-S019 is scoped to fixture parameters. [Draft deployment notes](https://github.com/ShieldedLabs/crosslink_book/blob/87a4b76796040fd715adf45ddd28c2663038f9ba/src/zips/draft-shieldedlabs-crosslink-staking.md#L1271-L1303). | Preserve the pending parameter and upgrade decisions. Treat rationale and incentive claims as separate work if proposed as formal guarantees. |

**Highest consequence.** Check the boundary that determines whether a staking
transaction belongs to a valid block. The draft explicitly calls out the
Ironwood-only rule and unsigned-address admission. Treat those as reported draft
gaps until the relevant verdicts are independently checked at the pin.

### Slash Forks

[Pinned draft](https://github.com/ShieldedLabs/crosslink_book/blob/87a4b76796040fd715adf45ddd28c2663038f9ba/src/zips/draft-shieldedlabs-crosslink-slash-forks.md)

| Lines and ZIP section | Registry and evidence | Remaining work or boundary |
|---|---|---|
| 15–170 Terminology, Abstract, Motivation, Privacy Implications, Requirements and Non-requirements | P-093, P-115/116, FC-S019 and the groups below | User adoption is a policy premise. Model agreement for nodes that adopted the same rules separately from intentionally incompatible adoption. |
| 173–252 Slash fork rules, Notation, Rules and valid sets, Constants | `zebra-crosslink/zebra-chain/src/parameters/slashfork.rs::SlashForkSchedule` merge and ordering tests. P-115/116 assume a selected rule and calendar. | No direct registry group for SF1–SF7. Add explicit canonicalization and refusal of invalid configs, proof-of-work-only ordering, duplicate identities, address consent, bounds and exact byte format. Mainnet MAX_TERMINATED depends on proposal sizing. |
| 253–289 Vote namespace, Security of the vote namespace | TL-S000/TL-V001/P-046/047 and P-017 provide adjacent height/frame context; `bft.rs::namespace_for_bft_height` filters and serializes the actual rule set. | No direct VN1–VN5 cross-ingress registry group. Compare existing hash invocation for exact bytes and configured-set activation behavior across votes, proposals, round entry and fat pointers. Track address-encoding and test-network upgrade domain differences identified by the ZIP. Treat the binding primitive as a premise. |
| 290–332 Slash forks in trailing finality certificates | FC-S014/020/021 include adjacent citation/path obligations; genesis and activation covered in part by FC-S005/019 | TF1–TF4 need exact canonical schedule, predecessor activation watermark inheritance and below/at PoW gate evidence. Keep no-rule, nonempty multi-rule and genesis cases. |
| 333–379 Excluding terminated finalizers | FC-S019 plus `Roster.tla::SlashEligible` for EX1/EX4. Weighted threshold TL-V001/P-010. Roster fixtures cover the only finalizer being excluded. | Confirm all-rule exclusion interval, pre-top-seat ordering, carry-forward, rewards isolation EX3, multiple rules/PoW-only schedules and the snapshot at A. Record empty-roster special case separately from the #547 decision. |
| 380–463 Burning bonds, Reorganizations, Worked example, Staking actions near the window | P-115 BB1–BB4 and BB6, P-116 W1, FC-S019 S2 ledger replay. `Slashing.tla` and `Staking.tla`. | Check all burn sets including same-block retarget, exact window endpoints, overlapping rules, commission arriving in A, pool invariance, spent/withdrawn bonds and branch-local recomputation after reorg. Separate model status from current Rust correspondence. |
| 464–527 Adopting a slash fork, Divergence and reconvergence | FC-S001/011/019, P-090/093 are adjacent; user config and schedule merging are direct code sources | No direct AD1–AD6 registry family. Separate user choice of rule/set and activation from technical replay/revalidation, rewrite from A−1, misbehaviour classification and preserving local finality. |
| 528–674 Applicability, Rationale and The slash window | P-115/116; W1 appears at 626 so retain it despite its rationale location | Validate the W1 arithmetic premises against staking calendar and A/W boundaries. Treat willingness to adopt and deterrence as intent, not observable consensus invariants. |
| 675–708 Deployment, Reference implementation and Open issues | No direct deployment proof; schedule merge code and FC-S019 are relevant | Network naming, empty-roster recovery and pre-activation announcements are open. Signed address and namespace differences merit separate ZIP/Rust alignment. |

### Network Protocol

[Pinned draft](https://github.com/ShieldedLabs/crosslink_book/blob/87a4b76796040fd715adf45ddd28c2663038f9ba/src/zips/draft-shieldedlabs-crosslink-networking.md)

Terminology, Abstract, Motivation, Rationale, Reference implementation and
References explain or locate requirements. Privacy implications describes
exposure and leaves mempool disclosure policy open (line 133). The
Non-requirements section (148) explicitly excludes transport delivery,
anonymity, fairness, rate limits and connection counts. Local liveness and
resource policies stay in the registry because they are supporting obligations.

| ZIP section | Normative requirement group | Registry and evidence / explicit gap |
|---|---|---|
| Requirements 136 | Authenticated encrypted peers, live BFT independent of bulk, discovery of the voting roster, verified catch-up, bounds before allocation, new-version vs malformed handling | Umbrella requirements. The rows below separate identity, admission, actual wire behavior and runtime service. |
| Transport 158 | STP session/identity and message limit, little-endian base messages, live/control/bulk channel use and live isolation | Candidate NET-S002 covers session isolation assuming authentication and STP semantics. Candidate P-076/P-077, P-091, NET-R001 cover related resource/service obligations. No registry claim found for STP wire conformance, overall reassembly/receive bound, or live-vote progress under competing bulk. STP wire citation and ZIP ownership are TODOs. `tenderlink/src/transport.rs` and `tenderlink/src/engine/runtime.rs:1112` describe upper-layer boundaries. |
| Message types 182 | Route by type/family, ignore unknown types, refuse malformed known contents without partial action | P-047/TL-S011 relate to usable vote groups; they do not cover all packet types or pre-parse allocations. Handler and constants in `zebra-crosslink/zebra-state/src/new_network.rs:75` and its receive loop. Extra types 0x47–0x4E on dev include certificate/stripped block paths that need a capability and compatibility inventory. |
| Hello 220 | One hello per session, version and flags, tolerate trailing extension bytes, no capabilities until hello | Direct Rust evidence `zebra-crosslink/peer-networking/src/protocol.rs:29,37,131,155,184`. Dev additionally sends flags 3 and 4 for certificate proofs and blocks without signatures (20–27), both absent in the draft table. No associated ZIP-level registry property found. NET-S002 supports the session boundary. |
| Peer addresses and discovery 237 | Configured seeds, address layout, address hints require same authenticated key, relay hole punch, discover roster seats | NET-S001 and NET-L001 refine configured-seed policy, NET-R002 covers selected bounded discovery/access and NET-S002 covers session attribution. First UDP hello observation is bounded and leaves authentication/useful delivery open. Wire tests/calls in `zebra-crosslink/peer-networking/src/protocol.rs:77,93,97`, discovery in `peer-networking/src/discovery.rs`. Exact address-list/hole-punch interoperability and end-to-end roster access remain gaps. |
| NewNet 276, Block relay 290 and Chain status 295 | Pull for blocks, TFCs and transactions. Treat advertised branch trees near the tip and advancing catch-up windows as hints. | FC-S002/F2 and FC-S010 cover selected fork choice and fetching the retained decided branch. P-090 is a catch-up candidate and P-091 is service policy. `zebra-crosslink/zebra-state/src/new_network/relay_tip.rs` is the branch/window implementation. Chain-status tree encoding, catch-up window progression and causal status-to-fetch correspondence remain gaps. |
| Block request and block chunk 337 | Exact request layout, best-chain lookup by height, offset and contiguous resume, ignore unsolicited, validate before relay | FC-S010 and P-090 relate to availability, with bounded request/backoff/recovery evidence in `zebra-crosslink/zebra-state/src/new_network.rs:1393,2039,2077,4008,5200`. No independent wire/behavior correspondence across unknown hash/height, multiple chunks, reorganization and alternate peer. |
| Transaction relay 370 | ID variants, pull, caps, exact count/length consumption and validation before relay | Direct parser/mutation and size tests in `zebra-crosslink/zebra-state/src/new_network/tx_relay.rs:119,149,194,466,492,545,562`; P-076/P-077/P-098 support resource accounting and NET-R002 checks selected relay counters. No formal registry mapping for tx byte conformance or complete validated-before-relay path. |
| Chain of TFCs 404 | Decided-length hint, consecutive range bounded by count and bytes, at least first decision when held, canonical nonempty TFC and fat pointer, fully verified quorum; exact conflict and unsolicited-next rules | SYNC-S001 covers safe replay from already accepted durable data, FC-S010/011/016/017 cover selected fork paths, FC-S020/021 cover exact citation/history identity, P-108 covers selected live decision admission/kernel callbacks, P-089/P-090 are candidate repair/catch-up. Rust `zebra-crosslink/zebra-state/src/new_network/bft_sync.rs:252,269,286,593,606,642,653,669` has bounded checks. **Stand-alone ZIP drift** at draft 424–441: each item is height, canonical TFC, fat pointer; dev transmits a TFC with empty parent certificate and a separate compressed parent certificate before the fat pointer, reconstructing the canonical TFC at receive (`bft_sync.rs:70–80,132–144,196–208,269–274)). The dev embedded ZIP documents the compression and lists flags/types for stripped signatures and proofs. Its “Proofs of certificates” section (576) is still a TODO for wire fields and verification policy. Own-code round trips verify internal encoding. Both wire agreement and separate exact “verified before using” guards need coverage. |
| Proofs of chain work 456, Tip 469, Proof 486 | Capability-gated work proofs to prioritize fetching, roots/header linkage/offset checks and size/count limits, do not use proofs as acceptance, do not download on proved finalized-chain conflict | FC-S001/F2 are local fork choice, P-090 covers eventual verified prefix, P-098 measures verification work. Existing Rust checks/source `zebra-crosslink/zebra-state/src/new_network/flyclient.rs:801,827,856,1045,1072,1354,1826`. Gap for formal end-to-end conformance from work evidence to download choice and full validation, with existing proof primitives taken as premises. |
| Peer identity and handshake 546, H1–H6 563–579 | Hello once per connection and periodic retry, verify exact key/session, current roster authorization, one session per seat, gate other frames, invalidate on close/rehandshake/removal | NET-S002 is partial implementation-side support. Selected Rust identity/roster and crossed-dial checks in `tenderlink/src/engine/runtime.rs:1064,1094,1487,2696,3463,4670`. **Stand-alone ZIP drift:** that draft specifies 98 bytes with Ed25519 public key and signature over handshake-derived message. Code adds a stable identity and tagged hot key/signature, and includes the identity in session derivation. **H4 policy discrepancy:** the standalone ZIP keeps the first seat binding; the crossed-dial test deliberately allows a preferred later authenticated session to replace it while preserving single-seat admission. The embedded ZIP delegates version-2 hello/seat choice to its BFT protocol ZIP, which explicitly says to keep the lexicographically smallest handshake hash (574–600). H4 already has an open decision in the broader roadmap. Exact deployed format, H1 schedule, late/replaced sessions and roster transition need explicit conformance. |
| BFT messages 587 | Known tags and reserved tags, whole proposal, before/after activation, channel assignment, per-frame cap by roster, signed votes and retransmission on eligible sessions, ignore other heights | TL-S011/P-047 cover semantic frame processing in selected cases; TL post-activation rule and P-082/084/086/P-091 support progress. `tenderlink/src/engine/wire.rs`, `tenderlink/tests/wire.rs` and runtime provide test hooks. Need byte-level interoperability against the Bounded Tendermint ZIP, live/bulk interference, retransmission/service and activation coverage. Review current payload paths separately from the “always whole” prose. |
| Coexistence 626 / Values 638 / Deployment 720 | Zcash block/tx validity unchanged, test network constants, Crosslink upgrade and BFT enablement at h1 | FC-S005 and TL-S000 cover activation pieces. P-076/P-098 are resource support. Nodes independently need a cross-ZIP constant/activation map, including roster source for frame limits. Mainnet constants, upgrade name, activation, pre-upgrade NewNet/STP operation, legacy P2P coexistence and DNS seed policy are unresolved wording/design items. |

### Synchronisation, wallet and resource guarantees

| Source | Requirement | Registry and gap |
|---|---|---|
| Networking ZIP § Block relay 290, § Chain of TFCs 404, § Proofs of chain work 456; finality ZIP § Activation stages 1135 and open issue 1555 | Fetch and validate a coherent block/TFC prefix, reconstruct roster, resume only after safe checkpoint | SYNC-S001 has bounded TLC with four node scenarios and Rust reconstruction/corruption controls under durability, configuration and stake premises. P-090 fixed target depends on availability and fair service; moving-tip lemma additionally needs guaranteed verified-prefix throughput above arrivals. `formal/consensus/catchup/Pull.tla`, `formal/consensus/moving_target/MovingTarget.tla`; `zebra-crosslink/zebra-state/src/new_network/{recovery,bft,bft_sync}.rs`. Trusted import provenance, whole-prefix/moving-tip compositional convergence and fresh trust for a node starting from nothing (book #542) remain open. Public recovery does not restore private signing authorization. |
| Finality ZIP § Finality for wallets 1067, WL1–2 | Coherent fin / best / depth / block and transaction status; mempool has no block status; notify after durable storage | P-117/P-118, FC-S018, FC-S004; `formal/consensus/spec/Wallet.tla`, `formal/consensus/wallet/{check,loopback}.py`, `zebra-crosslink/zebra-rpc/src/methods.rs:2697,2716`. In-process fork checks and authenticated HTTP notification schedules cover selected calls, including one or two real finality publications. Dev depth is separate. All-field single-view linearizability, broader concurrent schedules and remote delivery remain open. |
| Finality ZIP § Finality for wallets 1067, WL3 and § Light client protocol 1109 | Distinguish confirmation, node-reported finality and independent certification | P-119 tests display depth and reported final label. Commitment to TFC evidence and verification against roster/hot keys are conditional. Independent verification of roster/key provenance remains a missing normative mechanism (1133); server-reported local fin remains a distinct claim. |
| Finality ZIP WL4 1097–1107 | Initial finality exposure after release checkpoint / fin / recency | **Alignment gap** P-120. ZIP and model use fin-time freshness; agreed registry uses fresh best PoW tip and ready sync service plus durable/revalidated readiness and continued reporting during stalls/catch-up. Threshold, release/restore behavior and observed implementation conformance remain open. |
| Staking ZIP § Staking from wallets 1025–1069 | Ironwood-only action funding, issue and update bonds from current chain records, withdrawal finality, recovery from seed, node reads for bond, lockbox and rosters | P-116/FC-S019 cover selected withdrawal constraints and consensus independence; `STAKING_TRACE` selected reads provide evidence for branch/maturity. No integrated wallet-specific chain-to-seed restoration, live updates or RPC schema claim located. Draft TODOs identify RPC names/encodings and unimplemented enforcement of pools (#136). Staking review should own the stake-specific rule links. |
| Networking ZIP §§ Requirements, Non-requirements 136–154 and Transport 158 | Predictable message parsing caps and protection of live traffic are wire obligations. Connection counts, local rates and fairness are engineering policy. | P-076/P-077/P-105, NET-R001/R002 and P-091 cover selected supporting bounds or conditions. The wire caps require separate checks. Registered P-072/P-073 cover pool/allocation ownership, also distinct from whole-node resources. |
| Registry P-095–099 and protocol/analysis assumptions | Latency distributions, sustainable throughput, bandwidth, verification cost, recovery time and backlog | Agreed/candidate measurement scope, with no universal capacity or timing bounds. Existing P-110 timings and finite loopback are observations. Mainnet targets, end-to-end arrival/service margins and whole-workload memory/CPU bounds need evidence/design. No standalone performance ZIP is present. |

## Registry crosswalk

Each of the 115 top-level entries at the audit pin appears once under its main role. Requirements with
several dependencies also appear in the inventory above. Supporting obligations
are listed under their registry parent. The entries retain their registered
or candidate status at the original audit pin. The assessment adds P-121 as a candidate for the
selected follow-up.

| Main area | Role | Registry IDs |
|---|---|---|
| Trailing Finality — fork choice, history and local markers | ZIP lineage | FC-S001, FC-S002, FC-S003, FC-S004, FC-S005, FC-S006, FC-S008, FC-S009, FC-S010, FC-S011, FC-S012, FC-S013, FC-S014, FC-S015, FC-S016, FC-S017, FC-S018, FC-S019, FC-S020, FC-S021 |
| Bounded Tendermint — numbered local rules and voting | ZIP lineage | TL-S000, TL-S001, TL-S002, TL-S003, TL-S004, TL-S005, TL-S006, TL-S007, TL-S008, TL-S009, TL-S010, TL-S011, TL-S012, TL-V001 |
| Bounded Tendermint — fixed-height agreement and catch-up | Derived guarantees | TL-A001, TL-L001, P-002, P-003, P-005, P-006, P-007 |
| Finality, Tendermint and staking — authentic roster and quorum | ZIP premises, derived obligations and host obligations | P-008, P-010, P-011, P-012, P-013, P-014, P-015, P-016, P-017, P-018, P-019, P-020, P-021 |
| Bounded Tendermint — proposal, lock and round | ZIP lineage and derived obligations | P-022, P-023, P-024, P-032, P-033, P-040, P-041, P-042, P-043, P-044, P-045, P-046, P-047, P-053, P-057, P-058, P-078 |
| Bounded Tendermint — local durability and bounded state | ZIP persistence and implementation obligations | P-026, P-051, P-066, P-067, P-068, P-069, P-070, P-072, P-075 |
| Networking — seed discovery, capacity, fairness and sessions | Local engineering obligations and progress assumptions | NET-S001, NET-L001, NET-S002, NET-R001, NET-R002, P-076, P-091 |
| Networking and Finality — recovery, evidence and progress | Cross-component requirements and conditional progress | SYNC-S001, P-081, P-082, P-083, P-084, P-085, P-086, P-087, FC-L001, P-088, P-089, P-090, P-092, P-093 |
| Resource and performance measurements | Engineering budgets; Mainnet targets remain open | P-095, P-096, P-097, P-098 |
| Model-to-Rust and evidence workflow | Verification obligations across ZIP families | P-107, P-108, P-109, P-110 |
| Slash Forks and staking — burns and exposure | Direct draft rules; no general adoption result | P-115, P-116 |
| Trailing Finality — wallet observations | Draft section and separate approved policy | P-117, P-118, P-119, P-120 |

| Parent | Supporting obligations |
|---|---|
| TL-V001 | P-071 |
| P-026 | P-059, P-060, P-061, P-062, P-063, P-064, P-065 |
| P-072 | P-073 |
| P-069 | P-074 |
| P-076 | P-077, P-105 |
| P-078 | P-079, P-080 |
| P-090 | P-099 |
| P-091 | P-106 |
| P-093 | P-094 |

### Parent-certificate deferral follow-up

P-121 now observes intrinsic tail refusal with unresolved parent signatures in
an isolated node fixture. With snapshot context already available, an alternate
certificate for the decided parent is initially supplied only by digest. Four
Objective verdicts agree with completed harness outcomes, including acceptance
of the same valid TFC hash when the signatures are supplied. The harness accepts
the existing canonical digest representation through an explicit CHECK_POS input
mode. Full proof of work, other validity rules and network certificate delivery
remain outside this check.

The inherited inclusion-bound schedule keeps all PoW snapshots available and
configures no slash fork. Both an otherwise valid child with the wrong bound
and its valid counterpart defer while an alternate parent certificate is supplied
only by digest. Explicit full signatures let the valid child pass and make the
wrong-bound child reject, without changing the decided chain. Four actual
verdicts replay against the shared validation-order model. Reader controls
challenge premature refusal, wrong acceptance, missing verdicts and misleading
harness outcomes. Parent-relative checks with missing PoW snapshots remain open.
A deliberate comparison change that permits the inherited bound to rise makes
the final resolved-parent assertion fail. The production validator is restored
byte-for-byte before clean-pin verification; this control adds no production defect.

Two exact-count schedules carry one fewer or one more header than the node's
configured sigma. Both tails remain linked and preserve the first snapshot and
parent-history commitment; the long case alone loads a generated successor.
Canonical parsing succeeds, but validation refuses both malformed counts before
unresolved parent signatures can defer a verdict. Valid counterparts defer and
then pass with full signatures. Actual count metadata is checked against the
node's parameter, and both four-verdict captures replay the shared order model.
Separate lower- and upper-bound comparison faults produce the expected wrong
deferral and fail the real harness. Production source is restored byte-for-byte
after each control. Full proof of work and general header validity remain open.

A linked-tail counterpart changes only the last predecessor hash. It preserves
the configured header count, first snapshot and parent-history commitment, and
canonical parsing succeeds. Validation must refuse that one broken adjacency
before parent-signature deferral; the valid counterpart still defers and passes
with supplied signatures. The fixture retains disabled full-PoW premises and
establishes linkage-check ordering rather than full PoW validity.
A deliberate skipped-link comparison causes the expected wrong parent deferral
and fails the real harness. The production validator is restored byte-for-byte
before clean-pin verification.

### HTTP notification across finality publication

The selected WL1/FC-S018 fixture keeps a cookie-authenticated HTTP request
pending across a TFC decision and completes it after a citing PoW block
publishes the requested finality marker. An unauthenticated control receives
HTTP 401. Paired harness outcomes and writer, wallet, status and storage
observations check the same identity and publication boundary. S1 checks the
three status reads and L2 checks the synced write, cache and watch sequence.
A second schedule includes an earlier marker that leaves the target pending,
then a later marker that finalizes it. Its four actual status reads and two
synced publication sequences have the same independent comparisons. Select it
with `--updates 2`; both schedules run in the FC-S018 medium tier. A disposable
RPC fault that returns Finalized after the first watch update is rejected at the
pending-response assertion. The production RPC source is restored before the
positive rerun.
The fixtures use loopback HTTP, fixed linear histories and supplied valid
consensus evidence. Remote delivery, arbitrary schedules and a coherent response
containing all wallet fields remain open. Run `python3 -B
formal/consensus/wallet/notification.py --output DIRECTORY`, or use FC-S018's
medium tier. A preserved capture can be checked with `--capture DIRECTORY`.

The `--transaction` schedules exercise the existing transaction notification
method for a mined target. Actual state-service observations include the selected
tip, marker, mined position, confirmation count and classification. They replay
against the shared wallet WL1/WL2 rules and span each real FIN publication. The
exact final HTTP JSON is checked separately. A temporary early-return fault in
the RPC method is rejected after the below-target marker. The RPC source is
restored byte-for-byte before the positive rerun. The two-marker transaction's
HTTP and writer outcomes also match with the wallet recorder on, off and unable
to open. These fixed linear histories leave unified responses, arbitrary
reorganizations and remote delivery open. Use `--transaction --recording-controls`
for the recorder comparison.

The `--transaction --reorg` schedule starts a notification while an ordinary
transaction is mined on the selected branch. A pre-finality reorganization
moves the same transaction to a greater height on the new selected branch.
The first new-branch FIN covers its old height but remains below its current
containing block, so the request must remain pending. The next FIN finalizes
the current block and completes the authenticated HTTP request. Actual inner
transaction reads replay against the shared Wallet model, while HTTP outcomes,
watch updates and synced publications are checked independently. Controls
reject retaining the old mined position or branch and premature finality.
A deliberate state-service fault that caches the first mined height without
branch invalidation makes the real HTTP pending assertion fail at the first
marker. Production source is restored byte-for-byte before positive verification.
This fixed schedule keeps the transaction mined throughout; it leaves unknown
or mempool targets, arbitrary interleavings and remote delivery open.

### Native archived-decision service

The native STP fixture receives the exact signed height-1 decision, retains the
same authenticated session while the engine advances to height 4, and receives
the same bytes after abort/reopen on a fresh session with the same test identities.
The external audit compares all received bytes with the fixture, checks engine
heights and the exact applied tip across restart, and rejects changed replies
and stale-session attribution. The first connection can wake the engine and
retire height 1 before that request finishes. This establishes the selected
native sender service through engine advancement and reopen. Continuous live
to historical ownership, moving targets and fair service under load remain open.
A separate [two-node fixed-target check](consensus/catchup/NATIVE.md) composes the
native archive sender and historical receiver. The donor reopens its archive
before connecting to a receiver holding only genesis. Paired packet observations
and fetched admissions establish the transfer of heights 1 through 3. The exact
prefix, snapshots and voting rosters survive receiver abort/reopen, followed by
a fresh native status receipt. Recorder controls retain identical fixture inputs
and canonical harness and prefix outcomes in three modes. PoW snapshots and a
complete valid archive are supplied. Replay or collect the evidence using `python3 -B
formal/consensus/catchup/native_archive.py --capture DIRECTORY` or `--output DIRECTORY`.

A separate native continuation keeps the first transfer, restores the receiver
through height 3, and appends height 4 at the donor only after fresh receiver
status reaches it. The donor's pre-append status reaches the receiver before
its next archive request. Matched requests, receipts, exact replies and fetched
admissions connect the next transfer to the replacement session. The expanded
prefix survives another abort/reopen. TFC and snapshot identities come from the
fixture; voting rosters are compared across nodes and restarts and replayed
against the shared model. Independent clock/peer gates are the same with feedback
on, off and unable to open; transport evidence comes from the enabled capture.
This is one scheduled continuation, with snapshot availability and connectivity
supplied. General moving-target progress, continuous handover and load fairness
remain open. The existing SYNC-S001 runner selects it with
`--native-continuation-only` and retains captures under `--output DIRECTORY`.

### Unsupported-version verdict ordering

The parent-context refinement exposed an unsupported TFC version receiving
`CertificateUnproven` while signatures were unavailable. The Version rule and
the intrinsic-check ordering require final refusal from the proposal bytes.
The validator checks the supported version before the context-dependent checks.
The regression also retains a supported proposal that defers and then passes
when its parent certificate is supplied. Both header and version schedules replay
actual verdicts against the same parent-context model under fixed fixture inputs.

### Slash schedule verdict ordering

Two further parent-context regressions exposed a carried slash fork absent from
the configured schedule and a wrong required activation for an otherwise exact
scheduled rule being deferred as CertificateUnproven. Both comparisons use known
local rules. Their existing predicates run before parent certificate validation.
Parent-relative monotonicity retains its parent-state comparison. The shared
fixture keeps a supported proposal in each schedule that defers and then passes
with the alternate certificate. Both observed four-row schedules replay against
the same order model. The original failed runs are preserved separately from
the passing fix verification.
