--------------------------- MODULE SeedSharedLease ---------------------------
\* # Approved shared-place rotation — abstract parameters
\*
\* The user approved default node enablement with configurable timing values.
\* Rust has an explicit opt-in implementation; this abstraction is not a refinement proof.
\* It addresses the actual WAN case with seven configured seeds: four application-silent
\* established seeds and three ordinary borrowers occupied all available places; the
\* useful excess seed received no response during the 120-second observation. The
\* ordinary and finalizer floors remained intact.
\*
\* ## Current behavior and counterexample
\*
\* At the default 32-place setting, keep 8 ordinary peers, 16 finalizers, 4 seed
\* reservation owners and 1 unused replacement-trial place. Three further ordinary
\* peers borrow the shared places. Every established peer can remain connected.
\* An excess configured seed is not protected once four seeds are held, so
\* `joint_grant` refuses it at full occupancy before the recall path. Its demand
\* is not latched. The configured cursor advances only on a successful grant.
\* Repeated eligible requests therefore need not produce even one dial opportunity.
\* This is permitted with shared leases disabled, not merely failure of a 90-second
\* bound. The source correspondence is `joint_dials.rs` protected/demand/recall guards
\* and `seed_rotation.rs` successful-grant cursor; a separate checker exercises them.
\*
\* ## Concrete policy choice
\*
\* Approved **bounded rotating loans on shared places only**:
\*
\* 1. The four seed reservations, eight ordinary places, sixteen finalizer places
\*    and the replacement-trial place retain their protections. Shared accounting
\*    must not double-count an overlapping seed/finalizer identity.
\* 2. Each remaining shared place has a lease of length **L**. The lease applies to
\*    ordinary borrowers and excess-seed occupants alike, including an established
\*    application-silent excess seed. It is not a misconduct penalty.
\* 3. Remember eligible excess identities in FIFO order. Coalesce duplicate requests;
\*    skip already held identities; put a released identity behind existing waiters.
\* 4. When both classes are waiting, alternate excess-seed and ordinary grants.
\*    If one class has no eligible waiter, lend the place to the other without
\*    creating a duplicate or consuming a protected place.
\* 5. Expiry enables a recall intent, not fictional immediate capacity. Leave started
\*    dials alone until their terminal result or existing timeout. Reassign only
\*    after actual release. Existing protected owners are never lease victims.
\*
\* A shared service window must also suffice to finish the bounded stages of dial,
\* authentication, request, response and applicable verification: call that bound **D**.
\* The positive model requires **D < L** in its synthetic units. Rotating grants alone
\* is insufficient: a shorter lease can repeatedly remove an honest peer before any
\* verified useful response. No real D is established here. If no such bound is
\* available, preserving verified partial work across leases or a separately bounded
\* renewal policy needs review; silently assuming completed service is not acceptable.
\*
\* Node defaults are L=30s, service_window=3s, min_established=20s, recall_interval=1s
\* and max_releasing=1. They do not establish concrete D or release timing.
\* **Premises still requiring evidence:** D; maximum close/release delay **R**; maximum
\* interval **Δ** between actual scheduler opportunities; recall concurrency/rate;
\* and the composition with established-session grace. Abstract values remain parameters. Whether
\* verified useful service can renew a shared lease is also open: unconditional
\* renewal can recreate starvation, so it needs a hard limit or a narrower guarantee.
\*
\* The small TLA+ experiment uses synthetic completed release/grant opportunities,
\* unit-size places and stable eligible identities. It checks finite instances with
\* more excess seeds than shared places and continuous ordinary demand. It neither
\* models STP, pending/outbound release composition, useful responses nor proves a
\* wall-clock deadline. Any service bound requires independently justified R and Δ.
\* Rust extends the initial grant horizon at first Connected to at least
\* firstConnected + max(service_window, min_established, EVICTION_GRACE).
\* Therefore the L-only synthetic bound is not the concrete runtime horizon.
\* Model ordinary identity 0 aggregates demand; its recurrence is not per-key
\* ordinary fairness. ClassFloors fixes protected counts rather than deriving
\* live/pending/releasing accounting. Role churn, finite intent admission and
\* native control queues require separate source checks and assumptions.

EXTENDS Naturals, Sequences, FiniteSets

\* Abstract shared-place policy. Concrete defaults do not determine abstract step time.
\* SeedCapacity/SeedPressure distinguish allocation opportunities from transport
\* completion and preserve ordinary minima on whole-place recall. SeedRotation
\* rotates only actual grants. This model supplies the missing RELEASE premise.
\* Current keeps the production full-capacity fixed point: protected four seeds,
\* sixteen finalizers, eight ordinary peers and three shared ordinary loans.
\* Rotate expires only shared loans and alternates classes on released capacity.
\* A step is one completed scheduler/release opportunity, NOT a timer or packet.
CONSTANTS Rule, Lease, ExtraCount, CompletionSteps
ASSUME /\ Rule \in {"Current", "Rotate", "NoRelease", "SeedFirst", "FixedSeed"}
       /\ Lease \in Nat \ {0}
       /\ ExtraCount \in Nat \ {0}
       /\ CompletionSteps \in Nat \ {0}

OrdinaryMin == 8
FinalizerMin == 16
ProtectedSeeds == 4
Trial == 1
Capacity == 32
Shared == Capacity - OrdinaryMin - FinalizerMin - ProtectedSeeds - Trial
Places == 1..Shared
Extras == 1..ExtraCount
Ordinary == 0
Bound == 2 * (ExtraCount + 1) * (Lease + Shared)

VARIABLES owner, age, queue, place, preferSeed, waiting, ordinaryWait,
          completed, justUseful, ordinaryUseful
vars == <<owner, age, queue, place, preferSeed, waiting, ordinaryWait,
          completed, justUseful, ordinaryUseful>>

Held == {owner[p] : p \in Places} \ {Ordinary}
Eligible == Extras \ Held
QueueSet == {queue[i] : i \in 1..Len(queue)}
Min(a, b) == IF a < b THEN a ELSE b

Init ==
    /\ owner = [p \in Places |-> Ordinary]
    /\ age = [p \in Places |-> 0]
    /\ queue = [i \in 1..ExtraCount |-> i]
    /\ place \in Places
    /\ preferSeed \in BOOLEAN
    /\ waiting = [s \in Extras |-> 0]
    /\ ordinaryWait = 0
    /\ completed = [p \in Places |-> FALSE]
    /\ justUseful = {}
    /\ ordinaryUseful = FALSE

\* All seed and ordinary requests recur; no arrivals can overtake this FIFO.
\* Physical release at expiry is an explicit premise of the proposal, absent
\* in Current and the NoRelease control. No started dial is force-cancelled.
Tick ==
    LET expired == age[place] + 1 >= Lease
        release == expired /\ Rule \notin {"Current", "NoRelease"}
        q == IF release /\ owner[place] # Ordinary
             THEN Append(queue, owner[place]) ELSE queue
        seedTurn == release /\ Len(q) > 0 /\
                    (Rule = "SeedFirst" \/ preferSeed)
        selected == IF ~seedTurn THEN Ordinary
                    ELSE IF Rule = "FixedSeed"
                         THEN CHOOSE s \in {q[i] : i \in 1..Len(q)} :
                              \A t \in {q[i] : i \in 1..Len(q)} : s <= t
                         ELSE Head(q)
        nextQueue == IF ~seedTurn THEN q
                     ELSE SelectSeq(q, LAMBDA s : s # selected)
        finishing == {p \in Places : ~completed[p] /\ age[p] + 1 >= CompletionSteps}
    IN /\ owner' = IF release THEN [owner EXCEPT ![place] = selected] ELSE owner
       /\ age' = [p \in Places |-> IF release /\ p = place THEN 0
                                  ELSE Min(age[p] + 1, Lease)]
       /\ queue' = nextQueue
       /\ place' = IF place = Shared THEN 1 ELSE place + 1
       /\ preferSeed' = IF release THEN ~seedTurn ELSE preferSeed
       /\ waiting' = [s \in Extras |->
              IF seedTurn /\ selected = s THEN 0
              ELSE IF s \in Held /\ ~(release /\ owner[place] = s) THEN 0
              ELSE Min(waiting[s] + 1, Bound)]
       /\ ordinaryWait' = IF release /\ ~seedTurn THEN 0
                          ELSE Min(ordinaryWait + 1, Bound)
       /\ justUseful' = {owner[p] : p \in finishing} \ {Ordinary}
       /\ ordinaryUseful' = \E p \in finishing : owner[p] = Ordinary
       /\ completed' = [p \in Places |-> IF release /\ p = place THEN FALSE
                                        ELSE completed[p] \/ p \in finishing]

Next == Tick
Spec == Init /\ [][Next]_vars /\ WF_vars(Tick)

TypeOK ==
    /\ owner \in [Places -> Extras \cup {Ordinary}]
    /\ age \in [Places -> 0..Lease]
    /\ queue \in Seq(Extras)
    /\ Len(queue) = Cardinality(QueueSet)
    /\ QueueSet = Eligible
    /\ Cardinality(Held) = Cardinality({p \in Places : owner[p] # Ordinary})
    /\ place \in Places
    /\ preferSeed \in BOOLEAN
    /\ waiting \in [Extras -> 0..Bound]
    /\ ordinaryWait \in 0..Bound
    /\ completed \in [Places -> BOOLEAN]
    /\ justUseful \subseteq Extras
    /\ ordinaryUseful \in BOOLEAN

\* Only shared owners mutate; all protected roles and the trial stay intact.
ClassFloors ==
    /\ OrdinaryMin + Cardinality({p \in Places : owner[p] = Ordinary}) >= OrdinaryMin
    /\ FinalizerMin = 16 /\ ProtectedSeeds = 4 /\ Trial = 1
    /\ OrdinaryMin + FinalizerMin + ProtectedSeeds + Trial + Shared = Capacity

ProductionFixedPoint == Rule # "Current" \/ (Held = {} /\ QueueSet = Extras)
CheckedWaitBound == (\A s \in Extras : waiting[s] < Bound) /\ ordinaryWait < Bound
\* CompletionSteps bounds dial/authentication/request/verification work while
\* a place remains held. This is an external service-window premise, NOT a
\* conclusion from fair grants. Positive instances use CompletionSteps < Lease.
\* The short-lease control violates it without weakening grant rotation.
ServiceWindowFits == CompletionSteps < Lease
EveryExtraUsefulRecurring == \A s \in Extras : []<>(s \in justUseful)
OrdinarySharedUsefulRecurring == []<>ordinaryUseful
EveryExtraRecurring == \A s \in Extras : []<>(s \in Held)
OrdinarySharedRecurring == []<>(\E p \in Places : owner[p] = Ordinary)
=============================================================================
