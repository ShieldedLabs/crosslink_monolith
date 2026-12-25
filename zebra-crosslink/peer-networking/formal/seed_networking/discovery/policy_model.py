"""Bounded desired-policy transitions, independent of production code.

TTL and capacity are symbolic policy parameters, not chosen deployment values.
Record admission is an input: no eviction or source trust policy is prescribed.
"""
from dataclasses import dataclass, replace


@dataclass(frozen=True)
class Peer:
    identity: int
    group: int
    source: int
    public: bool = True
    address: int = 0


def select(sample, held, limit=2):
    """One table's already sampled bucket representatives, as in select_peers."""
    candidates = [p for p in sample if p.identity not in held]
    groups = {p.group for p in sample if p.identity in held}
    for i, peer in enumerate(candidates):
        if peer.group not in groups:
            candidates[0], candidates[i] = candidates[i], candidates[0]
            break
    return candidates[:limit]


@dataclass(frozen=True)
class State:
    records: frozenset = frozenset()
    provenance: frozenset = frozenset()
    failures: int = 0
    quiet: int = 0
    isolated: bool = False
    independent: bool = False
    queries: int = 0


def step(state, peer, *, available, controlled_sources, controlled_groups,
         threshold=2, persist=True, detect=True, ongoing=True, restart=False):
    """One scheduled service round, after source availability has stabilized.

    Availability includes a usable public address, local capacity, completed
    authentication and response within this round. Independent sources and
    groups are separate parameters; neither implies independent ownership.
    """
    if restart:
        return replace(state, records=state.records if persist else frozenset(),
                       provenance=state.provenance if persist else frozenset(),
                       failures=0,
                       quiet=0, isolated=False, independent=False)
    active = ongoing or not state.records
    usable = active and available and peer.public
    independent = usable and peer.source not in controlled_sources and peer.group not in controlled_groups
    quiet = 0 if independent else min(threshold, state.quiet + 1)
    return State(
        state.records | ({peer} if usable else set()),
        state.provenance | ({(peer.identity, peer.source)} if usable else set()),
        state.failures + int(active and not usable), quiet,
        detect and quiet >= threshold,
        state.independent or independent, state.queries + int(active))



@dataclass(frozen=True)
class Records:
    now: int = 0
    # (identity, source, expiry, public address label, group, last success)
    observations: frozenset = frozenset()


def record_step(state, peer=None, *, ttl=2, capacity=2, advance=False,
                restart=False, persist=True, authenticated=True, admitted=True,
                expire=True, bound=True, retain_source=True, retain_clock=True):
    """Abstract storage boundary; time advances independently of observations.

    Existing material survives restart without being refreshed. Capacity counts
    source observations, bounding provenance as well as distinct identities.
    """
    now = 0 if restart and not retain_clock else state.now + int(advance)
    observations = state.observations if not restart or persist else frozenset()
    if expire:
        observations = frozenset(o for o in observations if o[2] > now)
    if peer is not None and not restart and authenticated and peer.public and admitted:
        source = peer.source if retain_source else 0
        key = (peer.identity, source)
        previous = frozenset(o for o in observations if o[:2] != key)
        if not bound or len(previous) < capacity:
            observations = previous | {(peer.identity, source, now + ttl, peer.address, peer.group, now)}
    return Records(now, frozenset(observations))


@dataclass(frozen=True)
class Monitor:
    quiet: int = 0
    cooldown: int = 0
    confirmations: int = 0
    elevated: bool = False


def observe(state, *, verified, threshold, spacing, required, bypass=False):
    """Diagnostic policy only. The output is one extra discovery opportunity.

    Ordinary discovery continues outside the monitor. A positive observation
    denotes an independently verified response in this interval, regardless
    of whether the chain tip moved. Repeated observation of stale evidence
    is excluded by the input contract.
    """
    quiet = 0 if verified else min(threshold, state.quiet + 1)
    confirmations = min(required, state.confirmations + 1) if verified else 0
    elevated = (state.elevated or quiet == threshold) and confirmations < required
    probe = elevated and not verified and (bypass or state.cooldown == 0)
    cooldown = spacing - 1 if probe else max(0, state.cooldown - 1)
    return Monitor(quiet, cooldown, confirmations, elevated), probe


@dataclass(frozen=True)
class Observation:
    stage: str
    peer: int
    attempt: int
    at: int
    session: int | None = None
    record: int | None = None


def delivered(events, gaps):
    """One projected recovery witness. Every stage uses the same clock.

    Authentication binds a session. Ingress binds a particular record.
    Only the final verification is useful evidence. A caller is responsible
    for observing truthfully, including rejecting superseded sessions.
    """
    stages = ("offer", "request", "admit", "accept", "authenticate",
              "queue", "select", "complete", "verify")
    if tuple(e.stage for e in events) != stages or len(gaps) != len(stages) - 1:
        return False
    first, auth, queued = events[0], events[4], events[5]
    if first.at < 0 or auth.session is None or queued.record is None:
        return False
    for i, e in enumerate(events):
        if (e.peer, e.attempt) != (first.peer, first.attempt):
            return False
        if e.session != (auth.session if i >= 4 else None):
            return False
        if e.record != (queued.record if i >= 5 else None):
            return False
        if i and not 0 <= e.at - events[i-1].at <= gaps[i-1]:
            return False
    return True


def explore(tables, held, costs, turn, limit):
    """Prospective selection over distinct available source representatives.

    Each nonempty source has a stable position. One request follows the
    cursor. Spare requests prefer a new group, then lower transient cost.
    Neither ordering nor coverage is a statement about source ownership.
    """
    eligible = {i: [p for p in table if p.identity not in held and p.public]
                for i, table in enumerate(tables)}
    chosen = []
    groups = set(held.values())
    for slot in range(limit):
        options = [(i, p) for i, table in eligible.items() for p in table
                   if all(p.identity != q.identity for q in chosen)]
        if not options:
            break
        def order(item):
            i, p = item
            distance = (i - turn) % len(tables)
            return (distance if slot == 0 else 0, p.group in groups,
                    costs.get(p.identity, 0), distance, p.identity)
        source, peer = min(options, key=order)
        if slot == 0:
            turn = (source + 1) % len(tables)
        chosen.append(peer)
        groups.add(peer.group)
    return chosen, turn


def share_requests(recent, alleged, contested, policy):
    """Two extra requests, after sampling buckets and removing live keys.

    Only a contest for the second request advances the schedule. Configured
    seeds are entirely outside these counts. Returns (recent, alleged, turns).
    """
    if recent < 2 or not alleged:
        used = min(2, recent)
        return used, min(alleged, 2 - used), contested
    reserve = policy == "split" or (policy == "alternate" and contested % 2 == 1)
    return 2 - int(reserve), int(reserve), contested + 1
