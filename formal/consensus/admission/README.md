# Conditional receive service

`Admission.tla` checks the separate premise that an honest offer reaches a
queue. `Service.tla` starts later: two peers already have retained records in
the runtime receive carry. Each has two FIFO classes with depth two. The
target is second in either peer 1's nonbulk or bulk class. Busy records may
refill any serviced class, but cannot overtake its FIFO head. Peer selection
rotates after each processed record; a peer alternates its nonbulk and bulk
classes when both have work. TLC explores both starting peer positions, both
starting class preferences per peer, optional busy refills, and gaps of zero,
one or two synthetic time units between service turns.

Under these premises, the target is popped for receive handling within eight
completed receive services, hence within 16 synthetic time units **if**
successive completed services are at most two units apart. This bound is
reached in the modeled two-peer, two-class, depth-two queue: `ServiceSeven.cfg`
produces a schedule where seven completed receives leave the nonbulk target in
place. It does not claim that eight turns are needed for every initial cursor
or workload.
`ServiceIdle.cfg` allows a scheduled opportunity to pass without receive
service (for example, because other work exhausts the tick budget). It finds
a counterexample to service within eight scheduled opportunities; the
completed-service count is then smaller than eight. No wall-clock duration is
assigned to a synthetic unit.

The Rust receive loop in `tenderlink/src/engine/runtime.rs` rotates its peer
cursor, alternates its two pending classes per peer, pops FIFO heads, and
limits work by `max_receive_per_tick` (default 32). Cached payload completions
consume that same budget. Class 0 includes statuses, hellos, and other nonbulk
records; class 1 contains bulk records. The model's depth two is synthetic:
the default transport BFT consumer inbox is bounded by 8,192 messages and
64 MiB globally, and 1,024 messages and 8 MiB per peer. The runtime carry
uses those same count and byte limits, with class reservations and whole-tail
evictions. STP's default receive ring has 4,096 slots. None of these limits
establishes a bound on admission, retained eligibility, continuous processing,
or time between receive turns. A record can be rejected or evicted before the
modeled service interval; a processed record can fail validation or have no
current semantic use. These are separate obligations.

### Recurring opportunities before scheduling

[AdmissionWindows.tla](AdmissionWindows.tla) weakens the original admission
experiment's always-visible premise. Two authenticated sources offer status
every poll. Each must pass the upstream ring at least once in every G polls.
One inbox place is available per poll and drains before the next. The policy
under study remembers whose turn it is. If that peer is absent, other work
may use the place without consuming the absent peer's turn.

TLC checks admission of each source within every 2G polls for G = 2 and 3.
The claim owner must appear within G polls, then its successor within another
G. For G = 2 a three-poll limit fails. Other controls advance every poll,
always prefer the first source, or remove the ring premise. Each loses the
bound. Recurring visibility and a rotating priority can miss one another
when their timing is independent. This experiment assumes two fixed
contenders and actual polls. It supplies no STP premise or production policy.
[RefusedOffers.tla](RefusedOffers.tla) checks the separate retained-refusal ingress
rule with four stable identities in two classes, all fitting a single free
place each interval. A refused identity joins its class FIFO. Each service
boundary alternates class priority and grants the next interval's place.
Silence expires a claim. Peer 1 must reoffer every interval. In 89 states
it wins within five intervals. Four can fail. Fixed class priority, losing
refusals, retaining a silent claim indefinitely or hiding the target even
for one interval at a time each break the five-interval guarantee.

[The Hub comparison](../../../tenderlink/src/transport/refused_projection.rs)
checks 16,384 intervals across three or four synthetic authenticated peers
with a one-record, three-byte inbox. The independent projection predicts
the actual admitted peer or an unused turn. It checks duplicate refusals,
silent claims and divergence from three broken policies. Larger messages,
role changes, transactional recall and two-class shares have separate
regressions. The proof for fitting visible heads does not give a deadline
for variable-size arrivals, upstream ring visibility or runtime completion.
Run `python3 -B formal/consensus/admission/check_policy.py` with TLC on PATH.

### Conditional bound for arbitrary peer counts

[Rotation.lean](Rotation.lean) proves `peerService` for a stable ring of n
peers. A retained record at one-based FIFO rank r reaches rank zero within
2nr pops. While the target waits, skipping its peer decreases cyclic distance.
Choosing the peer decreases its remaining class turns. This assumes unchanged
rank and preference on other peers' turns, preference for the opposite class
after a pop, and no overtaking, eviction or session replacement. A pop may
reject the packet. Processing success and elapsed time require other premises.

`retained_status_reaches_runtime_within_peer_class_bound` calls the real
receive loop for 768 schedules over two to four peers and ranks one to four.
It varies the cursor, initial preference and subsets carrying bulk work.
The status must update the target member's sequence. Invalid bulk occupies
turns. The checker observes one pop per call and requires equality in 12
fully busy boundary schedules. Membership is supplied by the fixture here.
The HELLO check below covers identity separately.

### Checked Rust selection projection

Run `python3 -B formal/consensus/admission/selection_projection.py` from the
repository root with `rustc` available. It extracts the exact cursor, class
fallback, preference update and FIFO-pop call from the receive loop in
`tenderlink/src/engine/runtime.rs`, checks a pinned SHA-256 of that excerpt
(`3df2548388f274205998dfb8918efe2391f801f45fdba5a572968b828fab8eef`),
and checks the source queue's `pop(false)`-means-front premise. Any source
drift fails pending a fresh review; the generated test source and binary live
only in a temporary directory. This is a checked **source projection**, not a
call into `Network::receive` or a claim of runtime refinement.

The standalone Rust fixture supplies exactly two stable established peers,
fixed in-order *already admitted and retained* token records in the same two
classes, a chosen initial cursor and chosen per-peer preferences. Its
`ReceiveQueue` substitutes a FIFO of synthetic identifiers for byte records.
The original four hand-written tests remain: they compare projected Rust's
`(peer, class, token)` sequence with independently listed orders for a
nonbulk and a bulk target (queued after **seven completed** receives, popped
on the eighth), and check a cached-completion budget, empty-class fallback
and empty-peer skipping.

A fifth test enumerates both target classes, both starting cursors, both
starting class preferences for each peer, and all 256 eight-bit refill masks:
4,096 bounded masks in total. A set bit appends **one synthetic Busy record**
to the *serviced* FIFO tail after that completed turn, only if depth stays at
most two. Masks need not produce distinct queue traces. The independently
stated oracle checks that while the second-position target remains retained,
peer 0 receives at least `floor(t/2)` of the first `t` completed turns and its
target class at least `floor(v/2)` of its first `v` visits; hence the target
must pop by the fourth peer-0 visit, no later than completed turn eight. TLC
checks the model with nondeterministic refills separately. The projection finds
512 masks reaching turn eight for **each** target class, so the seven/eight
boundary is not vacuous. Synthetic append is an input premise, not verified
transport admission; it cannot overtake or evict the target. No decoding,
authentication, session change or downstream processing is projected.

`check.py` runs TLC with a private Java temporary directory, then calls
`selection_projection.py`; the latter can also run on its own. The queue stub
and surrounding scheduler differ from production `Network`; these checks do
not establish admission, retention under pressure, work per tick, a maximum
gap between completed receives or a wall-clock deadline.

## Conditional seed-capacity experiment

`SeedCapacity.tla` is a **policy alternative**, not an implementation claim.
It considers one configured, continuously eligible and requested seed key after
loss of a session, with two separate stages: a pending-dial place and an
outbound-session place. Each has two synthetic unit-sized slots; the seed can
hold at most one attempt/place at a time. Each opportunity performs exactly
one capacity decision, without competing arrivals or failed attempts. A
pending attempt remains in place until the outbound decision; the model does
not send a packet or authenticate a peer. The four opportunities are neither
seconds nor a NET-S001 deadline.

`SeedReserved.cfg` assumes one slot remains unavailable to ordinary peers in
**each** stage. The seed reaches outbound within two decisions. In
`SeedBorrowRecall.cfg`, ordinary peers initially borrow that place in both
stages, but recall is mandatory at the first full-stage opportunity and frees
one unit slot in one decision; outbound admission then takes at most four
opportunities. `SeedBorrowNoRecall.cfg` and `SeedUnreserved.cfg` show that a
full stage without recall can miss the four-opportunity bound. These finite
checks do not establish unbounded starvation. No default
reservation, eviction rule, or recall deadline is chosen here. The positive
checks rely on the assumed serialized decision cadence; there is no real-time
bound on a decision or evidence that ordinary peers keep receiving service.

The transport in `tenderlink/src/transport.rs` limits pending dials to 256 and
outbound slots (including pending local dials) to 32 by default, with per-key
coalescing and a full STP control ring that can delay handoff. Unlike the
model's separate stage quotas, pending dials count against outbound admission
in Rust. Neither cap alone creates a reserve. A locally
queued dial, outbound capacity, an STP-accepted connect command, a fresh
handshake packet and an authenticated session are distinct events. Thus this finite capacity experiment cannot
establish the NET-S001 packet deadline, a session guarantee, inbound diversity
or progress under ongoing ordinary arrivals.

`SeedPressure.tla` tests a separate, larger synthetic schedule: four **unit**
slots at each independent stage, a seed record of size two, and ordinary
records of sizes one or two, in the finite initial sequences defined in the
module. `PressureReserved.cfg` initially leaves two units free at each stage.
`PressureBorrowRecall.cfg` starts with each stage full of whole ordinary
records; every full-stage decision recalls **one tail record** without taking
the ordinary class below one unit. With no new
arrivals, no failure and one completed capacity decision per opportunity,
TLC checks outbound seed placement within six opportunities and service of
one retained ordinary pending record by the seventh. Reclaiming two size-one
records at each stage can use all six, as `PressureRecallFive.cfg` witnesses.
The no-recall and no-reservation controls fail the six-opportunity property.
`PressureOversize.cfg` requests four units for one seed while preserving one
ordinary unit in a four-unit stage. TLC reaches a full pending stage, recalls
one whole record, then waits: no legal further recall can free four units.
Even mandatory bounded recall cannot satisfy incompatible class minima and
record size. These are conditional alternatives, not an agreed class minimum,
borrowing or eviction rule. The ordinary service turn is explicitly scheduled
*after* seed admission: this model does not bound ordinary service during
pressure.
It does not model total connection accounting, concurrent replenishment,
per-key rotation, an inbound class, actual byte sizes or a transport session.

`SeedRotation.tla` isolates the separate **per-key selection** premise. In a
synthetic two-key schedule with continuously eligible A and B, an available
selection slot starts both by the second completed selection (`RotationAvailable`).
Each pending or connected key is skipped; an outstanding A does not consume
B's next selection. An intervening failed attempt consumes a decision and
refutes that two-*opportunity* bound (`RotationInterrupted`). With B initially
connected, failure of A leaves B connected in `RotationIsolated`; the
`RotationResetOthers` control deliberately clears all sessions and violates
that isolation property. Pending keys are a set, so one attempt per key is a
**representation premise**, not a proof about the transport's internal
handshake attempts. There is no actual dial capacity, packet emission,
handshake outcome, session identity proof, or failure-time limit here.

## Boundary to conditional catch-up

`formal/properties.toml` states that TL-L001 assumes fair delivery and
processing of *complete* evidence. Its `Pull.tla` separates `Status`, `Request`,
`Offer`, `Deliver` and `Process`; the fairness clauses permit arbitrary finite
delays and provide no finite deadline. The guided-only service argument in
`tenderlink/PROOF.md` instead requires finite STATUS(S), REQUEST(A) and BARE(V)
contracts for each correct ordered peer pair: a newly generated status must
arrive, an outstanding semantic response stream must offer a complete frame
**and** have it admitted, verified and processed, and current bare votes must
be processed. It explicitly does not infer REQUEST from a fair selection
order, an STP acknowledgement or merely having finite queue slots.

The local BFT ZIP describes periodic same-byte retransmission of own votes and
proposal, plus status hints and a frame in answer to a status/request. Neither
retransmission nor a request on its own supplies the end-to-end contracts.
`Admission.tla` assumes successful queue entry; `Service.tla` counts a retained
record being popped, without proving that it is fresh, complete, verified or
semantically consumed. The finite receive-turn bound does not prove STATUS(S),
REQUEST(A), BARE(V), TL-L001's actual transport premise, or any wall-clock
service constant. Both inbound and outbound diversity and loss of availability
versus evidence of misconduct remain outside these capacity schedules.

Run `python3 -B formal/consensus/admission/check.py` from the repository root
with TLC and `rustc` available; it runs both the models and the guarded Rust
selection fixture.

## Public connection slots (#342)

Run `cargo test --locked --lib transport::eclipse_tests::slot_` in Tenderlink.
`slots.rs` defines a finite relation over ordered seats. Protection counts
better-ranked incumbents. Replacement requires absence of a dominating
competitor. The test adapter supplies public IPv4 /16 and IPv6 /32 groups
and compares the protected set, acceptance and exact closing keys against
production. Private addresses and group exemptions remain outside scope.

The 6,912 full-table cases vary three roles per incumbent, eligibility masks,
operator membership, direction and arrival kind on one three-seat layout.
128 further cases vary pending classification and limits with one same-group
pending dial and no live outbound peers. Another 240 compare one live
outbound seat and one pending dial in a different group. Separate repeated handshakes check
stale proof rejection, retained admission age, renewed address grace and
sticky close intent. These are synthetic transitions from constructed
snapshots, including states that may be unreachable. No network delivery,
equal-time tie coverage or general refinement proof follows.

Run `cargo test --locked --lib directional_slots_follow_live_churn` in
Tenderlink for another 576 decisions with both directions present.
The test projects the ordered model onto the arriving direction and
checks the exact victim, repeated handshake age, departures and survival
of the opposite direction. It includes tied initial ages ordered by key.
A mutant pooling both directions changes admission in each direction.
Outbound handshakes here start with synthetic pending entries, bypassing
the earlier dial check. No independence of ownership follows.

Defaults are 64 inbound, 32 outbound and 256 pending. In each direction
configured peers and the top ceil(slots/2) proved finalizers are protected
from make_room, current before next, then oldest and lowest key. Reconnecting
peers occupy slots but cannot be victims. Ordinary inbound arrivals at
ceil(slots/8) exposed peers in their prefix need a local replacement even
with total space. Otherwise a full table ranks lower tiers then larger
groups first. Ordinary arrivals cannot skip a winning rank in grace. Known
arrivals can. Among eligible ties the newest, then greatest key goes.
Grace lasts 20 seconds from admission or, for advertised finalizer addresses,
from connection. A new handshake clears proof without resetting admission.

Outbound group checks happen at initiation. Advertised finalizers use a
separate share under the common pending cap. A configured ordinary dial
bypasses the prefix check but still needs total space. Protection from
eviction reserves neither a pending dial nor an outbound seat for a seed.

## Conditional service experiments

ServicePipeline separates admission, peer/class selection and completion.
TLC checks both target classes under continuous eligibility with admission
by tick two and one or two work ticks per selection. A second-in-class
record needs at most eight selections, hence 18 ticks including admission.
This means at most 18G elapsed only with a supplied maximum gap G including
work and initial delay. Controls remove admission or progress, conflate
selection with completion or demand completion one tick earlier. A full
upstream ring can exclude a peer before any scheduler turn. Current-roster
status priority in transport and runtime only covers specific inbox pressure.

The [network ZIP](../../../crosslink_book/src/zips/draft-shieldedlabs-crosslink-bft-protocol.md#liveness-over-a-lossy-network)
draft requires periodic identical own votes and allows either periodic
or Guided repair for proposals and decisions. Request-driven delivery in
[Tenderlink](../../../tenderlink/PROOF.md) needs useful pairwise service
within the relevant window. Neither bounded local turns nor a single
successful reconnect establishes those retransmissions or that premise.

These are desired policy experiments. They do not establish actual STP behavior,
implemented seed reservations, handshake completion, identity authentication,
message delivery, or evidence processing.

`SeedLifecycle.tla` keeps a configured desired key separate from its actual
opaque Absent/Pending/Connected observation. A failed attempt and one later
session loss retain the desired key. Weakly fair local retry assumes capacity
and a local attempt opportunity; strongly fair connection separately assumes
an honest reachable remote eventually succeeds among repeated pending attempts.
The latter is an environmental premise, not a consequence of retry fairness.
There is no finite retry, connection, or wall-clock bound. `Fair` checks eventual
connection and reconnection after the modeled loss. `NoRetry` permits infinite
absence, while `Unreachable` permits an infinite failed-attempt cycle. A pending
key represents one attempt; it does not refine STP's internal attempt machinery.

`SeedRecallService.tla` supplies the class floor missing from the earlier
`SeedPressure` schedule. At each independent synthetic Pending/Outbound stage,
four units contain three ordinary units and one finalizer unit. The seed needs
two units, initially borrowed by ordinary records. Two one-unit recalls preserve
one ordinary and one finalizer unit, then one admission advances the seed;
the two stages therefore need six completed opportunities. The next two turns
process a retained record of each class, in either order. `Fair` checks both
class floors throughout, seed placement by six turns, and both services by
eight. `NoRecall` refutes the seed bound, and `NoFloor` removes a finalizer unit
and immediately refutes its floor. Processing is a synthetic service mark;
there are no concurrent arrivals, record removal/replenishment, real byte
sizes, or dispatcher refinement. These bounds hold in completed decisions,
not in elapsed time, and do not establish ordinary/finalizer service under
continuing pressure.

Existing `SeedCapacity` covers reserved versus borrowed capacity and explicit
recall; `SeedPressure` covers variable-size whole-tail recall and the ordinary
floor; `SeedRotation` covers fair two-key selection, the opportunity cost of
failure, and retention of another connected key. Rotation is separate from
reachability: selecting every key cannot establish successful connection.

Run `python3 -B formal/consensus/admission/check_policy.py` with `tlc` on PATH.

## Conditional recovery proof

Run `lean +leanprover/lean4:v4.35.0 formal/consensus/admission/Recovery.lean`
from the repository root. The proof uses Lean Std. It is independent of TLC
and supplies no Rust refinement.

In [Recovery.lean](Recovery.lean), each stage must supply an event for the
same candidate and attempt within its own gap, on a common clock after
stabilization. Bind authenticated and later events to the resulting session.
Use an honest configured seed at bootstrap or an eventual independent honest
offer after loss. The offer must actually occur. The local policy still owes
a request, capacity, ingress and scheduling. Transport acceptance, successful
authentication, completed work and verification are separate premises.

* `useful` proves the sum of eight gaps from such an offer to verified work.
  Converting turns to time requires a bound on gaps between turns.
* `afterRetries` adds at most n times the per-round cost when a finite
  sequence of n bounded waits leads to an eligible offer. Include failure
  detection, cleanup and cooldown in that cost. The lemma assumes the chain.
* `eventual` requires no deadline on the offer. Countermodels cover empty
  ingress, a different session, and arbitrarily late independent supply.

These are general implications. A link can fail before service, queues can
stay full and discovery can be unavailable. The 90-second fresh-handshake
rule supplies none of the downstream premises. The six-decision schedule
and 18-tick example cannot be substituted without matching clocks, workload
and identities. Useful pairwise delivery remains stronger than one recovery.

### Current-roster status correspondence

`status_admission.rs` gives an independent finite eligibility relation for a
well-formed status after session identification: the sender is a current
member, its sequence exceeds any previous sequence, and any request token is
at most that sequence. The runtime sibling test
`status_admission_correspondence.rs` executes real HELLO and status receive
handling for 144 combinations, including next-roster-only identities. It checks
processed/rejected metrics, retained sequence and height, and drained receive
accounting. Capacity and completed service are premises; this does not assert
admission under queue pressure or a wall-clock service bound.

Run from `tenderlink`:
`CARGO_PROFILE_TEST_DEBUG=0 cargo test --offline --locked --lib status_admission_correspondence`.

### Configured requests and grants

Run `cargo test --locked -p peer-networking --features seed-simulation --test seed_scenarios configured_requests_through_shared_admission`
from Zebra. The [dial model](../../../zebra-crosslink/peer-networking/formal/seed_networking/models/dials.rs)
predicts three observations per service call. Compare the reservation set,
waiting FIFO and ordered commands with the real shared hub and a simulated
command endpoint. All keys are in distinct public groups. There are no live
peers, allow-list restrictions, kills or advertised finalizers in this slice.

The test varies pending and outbound limits from one to three, consumer
order, seed order, earlier ordinary requests, terminal failures, blocked
handoff and service at 59 versus 60 seconds. Across 576 seven-call schedules,
80 have just one effective place, no earlier ordinary request and no injected
failure. Prior to rotation, all 80 repeatedly reserved the first key. With
[shared rotation](../../../tenderlink/src/transport/seed_rotation.rs) they
alternate. The simulation cannot observe packets or remote authentication.

The shared handle permutes configured positions after both hub filters.
First occurrence fixes a key's ring position. Only a new local reservation
advances the cursor, including one awaiting command acceptance. A duplicate,
a refusal or a terminal failure does not move it. Configuration replacement
or process restart resets the cursor. Ordinary requests keep their positions.
A separate check compares all 15,624 request lists of length zero to five
over four configured keys and one ordinary key across all four cursors.
Rotation itself reserves no extra capacity and displaces no existing connection.

[Rotation.lean](Rotation.lean) proves the abstract scan rule. Given a
stable ring of n distinct keys and actual grants, choosing the nearest
eligible position and advancing past it serves each continuously eligible
target within n grants. The proof includes fixed-priority and intermittent
eligibility countermodels. Eligibility includes being requested and passing
the local filters and capacity checks at the grant. No time bound follows
from rotation alone.

The separate `deadline` theorem uses b waves of c grants covering n keys
(b × c ≥ n). The first c grants must arrive within B of loss or a fresh
packet. B includes existing loans, release and service. Each later grant
must arrive within W of the grant c places earlier. The target must remain
eligible until selected. With independent fresh dispatch bound D, the
sufficient deadline is B + (b − 1) × W + D. For recurring attempts with
B ≤ W this gives b × W + D. With two waves the joint initial and recurring
test is max(B, W) + W + D ≤ 90 in seconds. Count only grants where the scan
premises apply. With one place and two 60-second turns, 120 seconds already
exceeds 90 seconds. A local timeout is neither a grant guarantee nor a wire
observation. The Rust checks are bounded comparisons, not a refinement proof.

Run `lean +leanprover/lean4:v4.35.0 formal/consensus/admission/Rotation.lean`
from the repository root.

### Whole-message admission

Run the Tenderlink library tests filtered by `inbox_status_priority` and
`status_admission_correspondence`. [Inbox](inbox.rs) predicts the full
transport BFT inbox after a third record with a one-message peer limit.
10,368 cases vary tiers, stale sessions, structure, repeated keys, count
and bytes. Both possible victims, append and rejection must occur.

[Runtime carry](receive_room.rs) independently recomputes hypothetical
post-state occupancy from two peers' FIFO contents. 184,320 cases compare
retained lengths, queue accounting and the donor cursor for append, rejection,
cross-class reclaim from either peer and same-class status priority.
A single tail must suffice. Reservations constrain the pressured resources.
Transport protects matching next-roster messages from status displacement.
Runtime uses current membership. These are different predicates.

The fixtures call individual admission functions directly with synthetic
record sizes, including sizes too small for wire decoding. The separate
HELLO/status test covers well-formed records. None of these experiments
establishes a waiting-time bound during continuous overload.

### Conditional risk

Run `lean +leanprover/lean4:v4.35.0 formal/consensus/admission/RecoveryRisk.lean`.
For a finite population of weighted histories, assume the conditional
chance of no useful independent delivery in each window after all prior
misses is at most q/d with positive d. Then n consecutive misses have
probability at most (q/d)^n. The proof permits overlapping source-control,
group-control and residual service events using a union bound. It requires
bounds on their conditional probability mass. Counts of keys, groups or
sources alone supply no such bounds. A common outage can make successive
misses perfectly correlated. The counterexample checks that marginal rates
alone do not multiply. This provides no numerical estimate for the node.

### Shared pending and outbound capacity

For a configured key **without** a finalizer address, each grant consumes
one pending place and one outbound place. Pending advertised finalizers
count only against the first limit for this test. Live outbound finalizers
count against the second. The two-independent-stage experiments above
explore alternatives. [Capacity.lean](Capacity.lean) models this joint
accounting directly. Run `lean +leanprover/lean4:v4.35.0 formal/consensus/admission/Capacity.lean`.

For k distinct eligible requests, retain all fixed commitments including
ordinary and finalizer floors. Each limit must cover its own fixed usage
plus k. When both do, the minimum number of confirmed releases is the
larger of the two deficits with k added, floored at zero. Release borrowed
pending ordinary dials first because each frees both resources. Lean proves
feasibility, minimal total release and minimal live closures. A borrowed
dial becoming live cannot increase this deficit. If each completed recall
reduces it and intervening churn does not undo the reduction, capacity
becomes available within the initial deficit in completed recalls. A refill
can invalidate that premise. Keeping slots alone gives no class service.

Run the Tenderlink library test `configured_capacity_after_confirmed_release`.
It compares 3,120 grant decisions to enumeration of possible release sets.
It retains a live ordinary peer, a current finalizer and an ordinary pending
dial, varies both limits and optionally includes a pending finalizer.
It injects terminal events, then calls the production admission path.
It does not test a production recall scheduler. A local cancellation request
or local timeout supplies no evidence about STP's internal resource usage.
To apply the timing theorem, separately bound recall latency, prevent
refill from reclaiming the places and establish recurring grants.

### Opt-in recovery of one place

In Zebra's `[state]`, `network_seed_recovery_min_ordinary` enables
[one-place recovery](../../../tenderlink/src/transport/seed_recovery.rs).
Omit it for the default, rotation alone. A positive value below the outbound
limit sets the minimum number of ordinary live outbound peers that this
policy must retain during live recall. It does not guarantee that many
peers will connect or stay up. Recovery requires at least two pending places
so that other peers can still dial during an extended outage.

With no visible configured connection or pending configured attempt, a
public configured dial outside the advertised finalizer share can start
recovery. One place in each budget is held against ordinary refill when
vacant. First withdraw the newest eligible unsent public request, keeping
at least the specified combined ordinary live and pending count. Never
withdraw a handed-off command. If the outbound table is entirely live
and pending capacity is available, close at most one eligible ordinary
outbound above the live floor, newest first after 20 seconds of grace.
Configured, advertised finalizer, proved finalizer, reconnecting, inbound
and group-exempt sessions cannot be donors. Disconnect controls precede
the queued connect. Local close intent does not confirm remote teardown.

The first local seed reservation spends the claim even if it needed no
eviction. A failed or expired attempt leaves the claim spent. A visible
configured session ends the episode. Configuration replacement and restart
reset it. An unavailable seed can keep a place reserved indefinitely. This
policy can delay ordinary work, does not reserve multiple seed places and
does not supply a fresh-packet deadline. Transport counters
`seed_queue_recalls` and `seed_live_recalls` count withdrawals and live closes.

[SeedLoan.lean](SeedLoan.lean) checks the abstract claim and floor safety
rules for arbitrary event lists under fixed configuration. It excludes
external churn from floor preservation and assumes correct eligibility.
Run `lean +leanprover/lean4:v4.35.0 formal/consensus/admission/SeedLoan.lean`.
Tenderlink library tests matching `transport::eclipse_tests::recovery_`
compare 648 live-table cases and exercise queued versus handed-off work,
failure, timeout, refill, roster protection and reset. These use constructed
events. The loopback rotation test runs with recall disabled.

The Tenderlink test `recovery_waits_for_disconnect_control_before_handing_off_seed`
fills a real one-entry STP control ring after constructing two ordinary sessions.
Three blocked passes retain one closing session. The first drain permits only
its disconnect command. The second permits one seed handoff. The pump stops
before processing the dial, so this checks command order only.

### Request-driven delivery and ZIP retransmission

The BFT ZIP's [lossy-network rule](../../../crosslink_book/src/zips/draft-shieldedlabs-crosslink-bft-protocol.md#liveness-over-a-lossy-network)
in the draft retains periodic identical own round votes and permits Guided
repair of proposals and decisions. The runtime selects `Guided`:
`Engine::emit_replay` retains periodic bare own votes, while proposals, groups
and decisions require complete frames through `Engine::serve`. This matches the
draft choice of mechanism. Complete service remains conditional.

Run from `tenderlink`:
`CARGO_PROFILE_TEST_DEBUG=0 CARGO_BUILD_JOBS=2 cargo test --locked --offline --lib -- engine::runtime::catchup`.
The added `guided_delivery_replays_identical_bare_vote_on_rho_without_a_request`
checks no early ENTER replay and byte-identical offers at two rho boundaries,
with established peer membership and no inbound request. Existing schedules
exercise lost first requests, lost first replies, late replies and all replies
lost. In the last case repeated requests and offers leave the receiver behind.
These fixtures replace transport, bypass the host and do not test unsolicited
proposal/decision repair or establish PV/PC service.

[TL-L001](../../properties.toml) assumes recurring status, request, complete
reply delivery and processing opportunities eventually succeed, at one fixed
height and source round. Its weak/strong fairness premises permit arbitrary
finite delay. The guided [proof contracts](../../../tenderlink/PROOF.md)
add finite pairwise STATUS(S), REQUEST(A) and BARE(V) bounds, including fresh
offers, admission, verification and processing. Runtime status intervals,
request leases/backoff and responder polling supply local opportunities;
none establishes either end-to-end premise. An STP acknowledgement cannot
stand for processing complete evidence.

Inbound prefix diversity limits concentrated incoming occupancy. Outbound
prefix diversity and configured-key rotation concern locally selected paths.
Neither supplies the other's independence, honest reachability or useful
pairwise service. Loss, queue pressure, unreachable seeds or stalled replies
show loss of availability; they alone provide no signed evidence of misconduct.

### Concurrent seed provisioning

[Capacity.lean](Capacity.lean) proves an exact test for the arithmetic
premises of the [rotation deadline](Rotation.lean). Keep ordinary and
finalizer floors, count outstanding non-reclaimable work and require the
floors to fit. Let c be the smaller remaining pending and outbound count
after confirmed releases. For positive batch period p and dispatch delay d
within budget D, some allocation meets the arithmetic premises exactly when

    keys ≤ floor((D - d) / p) × c

For D = 90 and p = 60, all keys must fit together if d ≤ 30. Otherwise
no positive key count fits this bound. This is a sufficient service contract.
Earlier failures can free capacity sooner. The inequality cannot guarantee
release, repeated eligibility, a service pass or dispatch.

Run from zebra-crosslink with
`cargo test --locked --offline -p peer-networking --features seed-simulation --test seed_scenarios silent_cohorts`.
The test drives PeerManager and the shared hub with 1–6 distinct seeds,
1–4 pending and outbound slots each, and zero or one recurring ordinary
request ahead of the seeds. Each pass requests all keys. With no terminal
events and immediate simulated acceptance, the 60-second local expiry
rounds up to the next pass (7, 30, 45 or 46 seconds between passes).
At each expiry c seed grants rotate together. The largest observed interval
between successive handoffs is ceil(keys / c) periods when c is positive.
Of 768 schedules, 168 had no seed grants, 132 stayed within 90 seconds
and 468 exceeded it. These are enumerated cases, not probabilities.
The check requires at least three handoffs per seed in every positive
capacity case. No recovery option, live sessions, finalizer addresses,
STP packet timing or authentication are simulated here.

### Confirmed capacity release to fresh dispatch

The [loopback witness](../../../tenderlink/src/transport/capacity_dispatch_tests.rs)
compares the production scheduler to a reference table with one ordinary outbound
place and a separate reserved trial place. The initial peer is connected over
STP. Its accepted close retains ownership until the native terminal event.
The scheduler grants an eligible target a fresh dial after release, while a
one-entry control ring is occupied. The next service after the ring drains hands
that exact dial to STP, and the target socket receives its first UDP hello.

The control omits the second service. The same local grant remains queued and the
target socket receives no datagram during the controlled pump interval. The fixture
supplies continuous eligibility, terminal release and the next service opportunity.
Authentication of the fresh target, useful delivery and wall-clock service bounds
remain separate.

Run the witness from the repository root.

```sh
cargo test --locked --offline --manifest-path tenderlink/Cargo.toml --release --lib capacity_release_grant_and_fresh_dispatch_match_loopback
```

### Diagnostic windows

The Diagnostic namespace in [Recovery.lean](Recovery.lean) models the
[monitor](../../../zebra-crosslink/peer-networking/formal/seed_networking/discovery/policy_model.py).
For positive parameters, a run of threshold misses raises the diagnostic
from any initial state. A run of the required number of fresh independently
verified responses clears it even without tip movement. Across arbitrary
input streams, extra probe opportunities are separated by at least the
configured spacing. Bypassing cooldown violates the bound. These counts
are observation intervals. No interval duration, source independence,
execution of a probe or production detector follows from the proof.

### Proposed ZIP alternative for Guided repair

For protocol review, [Repair.tla](../spec/Repair.tla) would permit either
periodic retransmission or Guided repair for a retained proposal or decision.
Keep periodic own round votes, existing validity and signature checks, and
the same retention windows. Preserve the original signed content when
assembling a reply. The draft leaves deployment of the unavailable
hint open. No new wire encoding is active.

[RepairDraft.tla](../catchup/RepairDraft.tla) checks two sources, a capped
retry clock, relevant late acceptance, a rate-limited hint and an atomic
transfer to history. [RepairParts.tla](../catchup/RepairParts.tla) splits
request, receipt, validation and processing. Removing any corresponding
service assumption admits noncompletion. The two-part model rejects
partial authority and acknowledgement credit. These finite checks assume
the handoff and service stages that production must independently supply.

Tenderlink's default `persistent_payload_repair` keeps outlined evidence
within the height, configuration and pending count limits. Body timeouts
back off to 64 times the request timeout. A late invalid reply cannot
cancel a newer attempt to the same peer. A full pending set may still
defer other bodies. Merkle repair retains verified leaves within the scope and cache limits,
rotates eligible advertisers after initial selection and applies capped
exponential jitter per admitted leaf request. The persistent path stops active
fetches after interest retires. The tests cover sink refusal and retained complete
responses, without proving service for every peer or historical continuity.

In Guided mode the receiver renews authenticated requests carrying fresh
status while undecided. The source evaluates each admissible request against
retained evidence and serves the planner's complete response when there is
a gap. Count only admission, verification and processing of that response.
A genuine no-gap evaluation satisfies the evaluation obligation alone.
An expired lease or a skipped peer supplies no evaluation. Late replies may
still be processed. Request renewal never resets the pair's service clock.

This proposal uses [PULL(C)](../../../tenderlink/PROOF.md#observable-useful-service-premise-distinct-from-source-fairness)
for each ordered correct pair alongside STATUS(S) and separate BARE(V)
service for prevotes and precommits. Source-side REQUEST(A) alone cannot
guarantee a receiver's request overlaps a responder poll. Neither a finite
lease nor a successful status update implies this rendezvous.

Run `python3 -B formal/consensus/catchup/check_repair.py` with TLC.
[RepairWindow.tla](../catchup/RepairWindow.tla) fixes one pair, height
and planner result. A service opportunity advances one stage or loses the
exchange. With at most one loss, six stages suffice twice for Guided,
four twice for periodic delivery and two twice for Guided no-gap evaluation.
TLC checks 12 opportunities and rejects 11 for the combined contract.
Separate controls reach the last stage for every case and check unbounded
loss at each stage, stale or expired requests, incomplete evidence and
mixed exchanges. This finite bound assumes recurring opportunities and
stable evidence. Acknowledgement alone, a partial reply and unverified or
unprocessed data fail. [RepairClock.tla](../catchup/RepairClock.tla) adds a
separate clock. At most two units per opportunity suffice for 24 units.
TLC rejects 23 and finds a violation at 24 with unbounded delay. These
abstract units have no measured duration. Clock progress remains a premise.
This check establishes neither moving-round service nor ZIP adoption.

From Tenderlink run `cargo test --locked --lib guided_repair_`. The core
tests compare Guided with Reference periodic offers, lose the first reply,
serve again and pass complete frames into the receiver. One receiver
prevotes and the other decides with a three-vote certificate. The caller
supplies snapshots directly. Transport, leases, host validation and service
across height changes remain separate obligations.

Zebra's `write_bft_decision` stores a decision before the new BFT tip is
published. The two Zebra tests `pending_decision_warning_survives_reopen_until_decision_is_stored`
and `host_pending_recovery_pauses_until_the_exact_decision_is_stored`
exercise the durable boundary. Historical BFT requests can read those
rows. A request for complete signatures still needs signature availability.
Scope retirement clears live interests. A decision archive alone does
not establish continuous service of every original round or proposal.

### Receive calls before a retained pop

[Rotation.lean](Rotation.lean) bounds cached completions while a target
remains queued. Let K be the initial pending evidence count, B the positive
receive budget and P the position bound in FIFO pops (at most 2nr under
the stable rotation assumptions). The target is popped by call

    floor((K + 2 × (P - 1)) / B) + 1.

Every earlier successful busy receive call spends its budget on cached
completions and pops. Each cached completion removes a pending entry.
Each popped message adds at most one through `PayloadState::defer`.
Expiry and replacement can only lower this charge. Thus before the target,
at most K + P - 1 cached completions accompany at most P - 1 other pops.
Injecting deferred work outside that accounting would invalidate the bound.

The Tenderlink test `retained_status_waits_for_one_cached_completion`
executes a real outlined frame and retained body followed by a valid status.
One cached completion delays that status by one call at budget one and
zero calls at budget two. This bound starts after admission and requires
retention, stable peer positions and continued successful calls. A pop may
still encounter a stale session, unavailable permit or invalid evidence.

### Deterministic recovery from a discovery window

[Recovery.lean](Recovery.lean) counts attempts in one window, including
repeats. Suppose at most S controlled sources contribute up to s attempts
each, G controlled address groups contribute up to g each, and up to F
further attempts lack trustworthy provenance, honest reachability or
eligibility. With more than S × s + G × g + F attempts, at least one
lies outside all those exclusions. Equality can fail. Overlap between
controlled sets is allowed and makes this sufficient test conservative.

The `windowDelivery` theorem requires every remaining opportunity to be
an eligible honest offer within window width W. If the same-attempt stage
contracts in `useful` supply total delay D, verified delivery follows
within W + D after the window starts. This does not require a probability
model. A single delivery need not clear a multi-interval diagnostic.
The discovery checker covers 4,096 short windows including equality and
overlap controls. Production prefix limits count occupied slots, not all
attempts over time. They cannot supply these caps. Independent control,
honest availability and bounded service still need separate evidence.

### Configurable public peer budgets

Tenderlink `capacity_plan.rs` validates disjoint reservation
assignments and simultaneous pending and outbound occupancy. At 32 places
and four seeds the defaults allocate 8 ordinary, 16 finalizer, 4 seed
and 4 flexible places including one trial. A pending dial consumes both
budgets. A role label alone cannot prove eligibility or safe recall.

The Rust planner `admission_plan.rs` compares 65,536 two-peer schedules and
32,768 three-peer schedules. Both classes spend reserved counts and bytes
before sharing slack. Empty offers spend nothing. With three peers, a
silent owner and fixed borrower order can exclude the third forever.
Move each successful borrower to the tail. Keep other waiters in order
and append newcomers. The three-peer oracle uses last admission times.

In `Rotation.lean`, `AdmissionOrder.withinOpportunities` proves that a
continuously rostered session with n predecessors needs at most n+1
opportunities if each miss removes at least one predecessor and none join
ahead. Count only windows where the session offers a visible whole head
fitting its protected count and bytes. Silent peers need no visibility
assumption. Earlier receive ring drops can still hide every offer.
`SharedTransport::set_authenticated_admission` uses the planner on both consumer
inboxes, with a shared FIFO head per full transport key. Zebra enables it by default.
The head's current handshake must itself have proved the roster role to
use consensus priority. Unused budgets fund additional passes. On ingress,
a first offer may reclaim surplus whole records while protecting first
heads and both class floors. If distinct heads fill the inbox, record
one refused descriptor per authenticated key and reserve fitting turns
at service boundaries. Claims expire after one interval. A larger fitting
reoffer can wait for a new grant. Churn invalidates stale handshakes. New sessions depend
on the STP key authentication contract. No independence inference follows.

The live tests include mixed roles on one key, stale sessions, transactional
byte recall, later consumer attachment and a real one-message loopback
window. A delivery to the consumer may still be dropped by the runtime.

In the default runtime, `receive_admission.rs` remembers refused session
generations separately for control and bulk. In a later bounded pull it
moves visible refused heads first, alternating classes and preserving FIFO
within each peer and class. Missing peers hold no room. Existing admission
limits and the finalizer status exception still apply. At a one-message
budget the runtime test compares three authenticated HELLO participants
on synthetic sessions. Fixed order excludes the third. Rotating reoffers
admit all three for status and bulk decode turns. The bulk records are
invalid and cannot establish successful validation. Transport claims
and runtime reordering operate on different inputs and clocks.

`SharedTransport::set_joint_dial_policy` uses the capacity plan in `initiate`.
Zebra supplies the public peer policy by default, including when the table is omitted. It overrides one-place
recovery and withholds trial room. A configured seed uses seed capacity once,
including when its address has a finalizer hint. Actual proved outbound
finalizer service independently credits the finalizer minimum; an advertised
address alone supplies no such proof. The nonseed finalizer cap remains intact. Excess
seeds compete for flexible room. Public ordinary peers can borrow idle
places. A seed or finalizer below its share may withdraw an unsent loan
or recall a live borrower after grace. Started ordinary dials delay live
recall. Observed seed demand survives failures while still unfulfilled. A live
configured contact in either direction satisfies that demand without consuming
an additional outbound reservation. An advertised address is not evidence of
current roster membership.

`slots.rs` searches for a minimum release on 9,504 public snapshots with
one protected seed demand. The transport tests also exercise four seed
places, sixteen finalizer places, overlapping roles, started commands
and retry after failed grants. Lean `JointDials` proves the arithmetic for
each dimension under stable classifications, valid initial shares and
actual release. Local expiry does not establish STP release. Roster
changes and command completion need separate checks. A trial can start only
in the spare place with a full incumbent set, no pending dials and a new
public group. Promotion rechecks both handshakes, group counts, incumbent
protection and the 30-second limit under the hub lock. The caller is
responsible for verification. Stale or ineligible donors cannot be retired.
The ignored loopback test `joint_dials_reach_second_seed_while_first_is_still_pending`
requires a complete HELLO and an outstanding silent dial. It does not
exercise public prefix recall or useful protocol verification.

Live one-place recovery remains opt-in. On loss of a visible configured
session, including local close, established recall waits ten seconds by
default. The incumbent's existing grace still applies. Free grants and
unsent withdrawals need no delay. Aggregate hub snapshots distinguish
occupied places from visible sessions and queued from started commands.

### Public internet transport experiments

The ignored [WAN fixture](../../../tenderlink/src/transport/wan_tests.rs) runs actual
STP endpoints on explicitly supplied public addresses. Set exact source IPs with
`WAN_ALLOWED_IPS` on the server and pass its public `WAN_PEER` lines to the
client through `WAN_PEER_FILE`. Use `WAN_MODE=fresh`, `strict`, `excess` or `rotate`.
Authentication preflight has enough capacity for the manifest under the real group
rule. The policy measurement uses 32 outbound places with the default class floors.
A complete result requires every responsive endpoint, negative controls and the
full measurement interval. A missing tail control fails preflight.

A response echoes a one-use request nonce and carries a HELLO signed by a pinned
fixture key for the exact current STP handshake. Each reply must arrive within
three seconds. Rolling freshness defaults to three seconds and can be set explicitly
with `WAN_FRESHNESS_MS`; it must also cover request pacing and service gaps.
These are experimental observation thresholds. Test roster keys supply finalizer
classification. They do not establish a chain roster or useful verified consensus
repair. Application-silent and heartbeat-only peers can complete handshakes without
getting response credit. A pressure phase need not admit these extra unprotected
peers. Its required negative controls were exercised during preflight.

The [blackhole recorder](../../../zebra-crosslink/peer-networking/formal/seed_networking/traces/wan_blackhole.py)
never replies. Its receiver-local start and end markers bound an independent wire
capture. Count byte-distinct handshake-prefix datagrams against all prior bytes,
including an old retransmission arriving late. These observations do not decode STP
or prove a new dial command. The checker rejects missing markers, incomplete client
samples and insufficient attempts. A strict case uses at most four seeds. Five
seeds with four reserved places require explicit best effort and can miss 90 seconds.

Distinct regions and address groups under one provider and test account establish
configured diversity only. Keep raw captures, public test manifests and deployment
access local. These tests supply no general internet timing bound or automatic
a general safety or liveness proof. Default enablement is a separate approved rollout decision.

The initial three-region run authenticated all 51 endpoints, including 42
responsive peers. Six application-silent and three heartbeat-only peers got no
response credit. With four configured seeds, the 120-second policy interval
retained its floors through 1,814 samples and observed the responsive seed after
about 0.6 seconds. Competing packets numbered 14,214, with no inbox refusals.
This measured connection contention without establishing saturated admission.

With seven seeds, 1,853 samples kept the class floors but the responsive excess
seed never received admission. Four established application-silent seeds retained
the protected places. Existing unprotected requests cannot recall ordinary surplus
at full occupancy. Ordered seed selection supplies no recurring shared opportunity,
even when an earlier ordinary request refills freed capacity. The user approved
parameterized shared rotation, and later approved default enablement.

A second three-region comparison used the same frozen client build with leases
disabled and enabled. The disabled case kept 1,926 floor samples but never
admitted the useful seventh seed. With explicit test inputs of 30-second leases,
3-second service windows, 20-second minimum establishment, 1-second recall pacing
and one outstanding release, all seven seeds handshook. The useful seed first
answered 41.566 seconds after demand and answered in three distinct verified
sessions. Across 3,236 samples, class capacity and five-second rolling freshness
had zero violations. Maximum same-session verified reply gap was 1.139 seconds.
The individual reply deadline stayed three seconds. An exploratory three-second
rolling-window run failed freshness and is retained as a negative timing control.

`rotate` requires all five explicit `WAN_LEASE_MS`, `WAN_SERVICE_WINDOW_MS`,
`WAN_MIN_ESTABLISHED_MS`, `WAN_RECALL_INTERVAL_MS` and `WAN_MAX_RELEASING` inputs.
`WAN_EXPECT_RECURRING=1` requires useful replies in at least two verified sessions.
The user later approved these values as configurable production defaults; the
measurements remain bounded observations. Servers restarted between
cases, so pinned keys changed; each case retains its own complete manifest.
Raw logs, build hashes and manifests were archived locally. Both batches of three
nodes were deleted and every exact ID returned HTTP 404. Estimated total compute
is $0.18 before tax and transfer. The test remains transport fixture evidence.

The five-blackhole receiver check maintained 11 ordinary and 16 test-finalizer
connections with response freshness below ten seconds. Across 125 seconds and
9,923 client samples, each receiver saw four distinct handshake-prefix datagrams.
Identical repeats were excluded. The longest receiver-local observed gap was
60.155 seconds. All observed first, recurring and tail intervals met 90 seconds.
This is best effort under the conservative provisioning check. Faster observed
transport release does not establish its worst-case timing assumptions.

The strict four-blackhole comparison checked 125 seconds and 10,144 client samples.
Each receiver saw five distinct handshake-prefix datagrams. The largest observed gap
was 30.096 seconds. All 27 held fixture links remained present with response freshness
below ten seconds. This finite observation supplies no worst-case transport release
bound. Both captures and independent verdicts were retained locally, then all three
owned cloud instances were deleted and their exact IDs returned HTTP 404.

### Conditional shared-place recurrence

[SeedSharedLease.tla](SeedSharedLease.tla) records the approved shared-place policy and
its explicit timing and service premises. Four protected seed owners, eight
ordinary owners, sixteen finalizer owners and the trial place retain protection
in the disjoint default instance. Only the three shared places rotate. The model
alternates ordinary and excess-seed preference and keeps a FIFO within each class.
Its service completion bound D must fit inside lease L. Actual release and timely
scheduler turns remain premises. There is no production wall-clock bound here. Rust preserves the grant horizon
and, on first connection, extends it through the maximum of service window,
minimum establishment and existing eviction grace. This differs from the model’s
L-only abstract horizon. Native terminal release, bounded control service and
scheduler opportunities remain separate premises. The model fixes protected
counts and pre-admits stable identities. Ordinary demand is one aggregate identity,
so its recurrence does not prove a turn for each ordinary key. It does not model
finite intent admission, role churn or pending/live/releasing accounting.

Run `python3 -B formal/consensus/admission/check_seed_shared_lease.py` from the
repository root. Three positive finite cases check recurring grants and useful
completion. Their reachable-state counts are 99, 300 and 429. Five temporal
controls remove actual release, fair class selection, fair seed selection or a
sufficient service window, or retain the current full-capacity policy. Each has
a counterexample. The separate Rust fixture copied the actual Hub source, refused
the same excess seed 121 times over 7,200 synthetic seconds, then granted it when
a place was released. That constructed-state check complements the actual WAN
observations. Its times are simulated. It supplies no additional network evidence.

The overlap regression separately exercises a configured address with a finalizer
hint beside sixteen proved finalizers. It must recall one ordinary borrower, wait
for terminal release, then use one seed reservation. Production tests also check
proved dual-role service credit, demotion, configuration churn and inbound seed
satisfaction. These are source-level controlled-state checks; the preceding WAN
comparison used its recorded frozen build before this later overlap correction.

The strict node configuration check also includes shared-loan retention and
configured recall pacing. A reproduced 120-second recall interval previously
passed startup yet serialized reserved seed grants beyond 90 seconds even with
immediate terminal releases. It is now rejected. Four seeds with the explicit
one-second test interval have an 84-second conservative local allowance and
at most six seconds for aggregate external release, service and fresh dispatch.
Concurrency determines the number of conditional release batches; it does not
prove their duration. Omitting an external budget reports the maximum compatible
assumption, and cannot verify it. Best effort remains an explicit weaker option.

New ordinary intents are now checked before the finite retained-entry limit.
A controlled production trace previously let 32 protected-group-blocked offers
exclude 100 reoffers from an eligible outside-group peer. The gate admits work
that fits now or can fit after a real shared owner releases, ignoring temporary
lease age. Full-key aliases of held or native-owned identities also cannot fill
the registry. Genuine capacity waits and accepted one-shot intents survive.
Both regressions fail when only this gate is removed in copied source.
The full transport suite passes 133 tests. Later group churn does not evict
accepted intents, so per-key admission under that churn remains conditional.
