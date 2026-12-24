#!/usr/bin/env python3
"""Finite, deterministic functional checks; no node or network access.

This desired-policy model is independent of the Rust implementation. Its
bounded progress claim is conditional on explicit bounded service assumptions.
"""
from dataclasses import dataclass, replace
from itertools import combinations, permutations, product


@dataclass(frozen=True)
class Peer:
    identity: int
    group: int
    source: int
    public: bool = True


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



def check_composition():
    # Each event must refer to the same candidate and attempt. The model
    # observes STP acceptance and authentication only at its boundary.
    stages = ("request", "admit", "accept", "authenticate", "verified")
    def delivered(events):
        if not events:
            return False
        key = events[0][0]
        return tuple(events) == tuple((key, stage) for stage in stages)

    complete = [(1, stage) for stage in stages]
    assert delivered(complete)
    for i, stage in enumerate(stages):
        assert not delivered(complete[:i])
        assert not delivered(complete[:i] + complete[i + 1:])
        assert not delivered(complete[:i] + [(2, stage)] + complete[i + 1:])

    # Service windows are conditional. Each stage has a finite gap bound,
    # including the source opportunity and local admission. A failed attempt
    # consumes its own budget before the next source opportunity.
    for gaps in product((1, 2), repeat=len(stages)):
        for failed_at in range(len(stages)):
            attempts = [complete[:failed_at], [(2, stage) for stage in stages]]
            assert [delivered(a) for a in attempts] == [False, True]
            elapsed = sum(sum(gaps[:len(a)]) for a in attempts)
            assert elapsed <= 2 * sum(gaps)


def check_reputation():
    # Single authenticated identity. Availability and independently verified
    # misconduct are separate inputs. Penalties expire even across restart.
    for ttl in (1, 2, 3):
        for events in product(("failure", "success", "evidence", "restart", "tick"), repeat=5):
            transient = penalty = 0
            last_evidence = None
            for now, event in enumerate(events):
                penalty = max(0, penalty - 1)
                if event == "evidence":
                    penalty = ttl
                    last_evidence = now
                elif event == "failure":
                    transient = min(ttl, transient + 1)
                elif event in ("success", "restart"):
                    transient = 0
                else:
                    transient = max(0, transient - 1)
                assert bool(penalty) == (last_evidence is not None and now - last_evidence < ttl)
                assert 0 <= transient <= ttl
                if event == "restart":
                    assert not transient


def check():
    if not __debug__:
        raise RuntimeError("Policy checks require Python assertions")
    check_composition()
    check_reputation()
    checks = 0
    peers = [Peer(i, i % 3, i % 2) for i in range(4)]
    # Enumerate sampled representatives, ordering, live subsets and dial caps.
    # Bucket uniqueness is an input here, not a conclusion about hash collisions.
    for n in range(1, 5):
        for sample in permutations(peers, n):
            for bits in product((False, True), repeat=n):
                held = {p.identity for p, bit in zip(sample, bits) if bit}
                dials = select(sample, held)
                groups = {p.group for p in sample if p.identity in held}
                assert len(dials) <= 2
                assert all(p.identity not in held for p in dials)
                if any(p.identity not in held and p.group not in groups for p in sample):
                    assert dials[0].group not in groups
                checks += 1
    # All small source/group-control sets, independent service positions, and
    # unavailable prefixes. Positive recovery is required only when an honest
    # configured seed OR eventual independent public source is actually served.
    controls = [frozenset(c) for n in range(3) for c in combinations(range(2), n)]
    recovered = 0
    for cs, cg, prefix, position in product(controls, controls, range(3), range(3)):
        independent = next((p for p in peers if p.source not in cs and p.group not in cg), None)
        if independent is None:
            continue
        state = State()
        for _ in range(prefix):
            state = step(state, peers[0], available=False, controlled_sources=cs, controlled_groups=cg)
        if prefix == 2:
            assert state.isolated
        for round_no in range(3):
            state = step(state, independent, available=round_no == position,
                         controlled_sources=cs, controlled_groups=cg)
        assert state.independent
        assert state.queries == prefix + 3 <= 5
        assert (independent.identity, independent.source) in state.provenance
        restored = step(state, independent, available=False, controlled_sources=cs,
                        controlled_groups=cg, restart=True)
        assert restored.records == state.records and restored.provenance == state.provenance
        assert restored.failures == 0
        assert not restored.independent  # Stored records are not live evidence.
        recovered += 1
    independent = Peer(9, 9, 9)
    base = State()
    for _ in range(2):
        base = step(base, independent, available=False, controlled_sources=set(), controlled_groups=set())
    assert base.isolated and not base.independent
    assert not step(base, replace(independent, public=False), available=True,
                    controlled_sources=set(), controlled_groups=set()).independent
    # Negative controls must falsify the desired claims without a network trace.
    no_detector = State()
    for _ in range(2):
        no_detector = step(no_detector, independent, available=False, controlled_sources=set(), controlled_groups=set(), detect=False)
    assert not no_detector.isolated
    known = step(State(), peers[0], available=True, controlled_sources={0}, controlled_groups={0})
    stopped = step(known, independent, available=True, controlled_sources={0}, controlled_groups={0}, ongoing=False)
    assert not stopped.independent
    lost = step(known, independent, available=False, controlled_sources=set(), controlled_groups=set(), restart=True, persist=False)
    assert not lost.records and not lost.provenance
    # Sources remaining unavailable permit diagnosis, never unconditional recovery.
    assert not base.independent
    assert (checks, recovered) == (632, 99)
    print(f"PASS: {checks} selection cases; {recovered} bounded service compositions; 4 negative controls")


if __name__ == "__main__":
    check()
