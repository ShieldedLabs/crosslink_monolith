#!/usr/bin/env python3
"""Finite, deterministic functional checks; no node or network access.

This desired-policy model is independent of the Rust implementation. Its
bounded progress claim is conditional on explicit bounded service assumptions.
"""
from dataclasses import replace
from itertools import combinations, permutations, product

from policy_model import Monitor, observe, Peer, Records, State, record_step, select, step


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


def check_records():
    # An independent history oracle tracks successful admissions and deadlines.
    cases = 0
    peers = (Peer(0, 0, 0), Peer(0, 0, 1), Peer(1, 1, 1))
    for ttl, capacity in product((1, 2, 3), (1, 2)):
        for events in product(range(7), repeat=5):
            state, expected, now = Records(), {}, 0
            for event in events:
                peer = peers[event] if event < 3 else None
                tick, restart = event == 3, event == 4
                now += int(tick)
                expected = {key: end for key, end in expected.items() if end > now}
                if peer is not None:
                    key = (peer.identity, peer.source)
                    if key in expected or len(expected) < capacity:
                        expected[key] = now + ttl
                # Unauthenticated and nonpublic observations must not refresh.
                if event == 5:
                    peer = peers[0]
                elif event == 6:
                    peer = replace(peers[0], public=False)
                state = record_step(state, peer, ttl=ttl, capacity=capacity,
                                    advance=tick, restart=restart,
                                    authenticated=event != 5)
                assert state.now == now
                assert state.observations == frozenset((*key, end) for key, end in expected.items())
                assert len(state.observations) <= capacity
            cases += 1
    # Paired negative controls demonstrate that each obligation is observable.
    first, second = peers[:2]
    stored = record_step(Records(), first)
    assert record_step(stored, second, admitted=False) == stored
    assert record_step(stored, restart=True) == stored
    assert not record_step(stored, restart=True, persist=False).observations
    full = record_step(stored, second, capacity=1)
    overflow = record_step(stored, second, capacity=1, bound=False)
    assert len(full.observations) == 1 and len(overflow.observations) == 2
    sourced = record_step(stored, second)
    erased = record_step(stored, second, retain_source=False)
    assert {o[1] for o in sourced.observations} == {0, 1}
    assert {o[1] for o in erased.observations} == {0}
    aged = record_step(stored, advance=True)
    expired = record_step(aged, advance=True)
    stale = record_step(aged, advance=True, expire=False)
    assert not expired.observations and stale.observations
    restored = record_step(aged, restart=True)
    reset = record_step(aged, restart=True, retain_clock=False)
    assert not record_step(restored, advance=True).observations
    assert record_step(reset, advance=True).observations
    return cases


def check_monitor():
    checked = 0
    for threshold, spacing, required in product((1, 2, 3), (2, 3), (1, 2)):
        params = dict(threshold=threshold, spacing=spacing, required=required)
        for history in product((False, True), repeat=8):
            state = Monitor()
            probes = []
            elevated = False
            for i, verified in enumerate(history, 1):
                state, probe = observe(state, verified=verified, **params)
                if i >= threshold and not any(history[i-threshold:i]):
                    elevated = True
                if i >= required and all(history[i-required:i]):
                    elevated = False
                assert state.elevated == elevated
                if probe:
                    assert elevated and not verified
                    assert not probes or i - probes[-1] >= spacing
                    probes.append(i)
                if elevated and not verified:
                    assert probes and i - probes[-1] < spacing
            if not any(history):
                assert probes == list(range(threshold, 9, spacing))
            checked += 1
        state = Monitor()
        for _ in range(threshold + 1):
            state, probe = observe(state, verified=False, bypass=True, **params)
        assert probe  # Forbidden adjacent opportunity when cooldown is bypassed.
    assert checked == 3072
    return checked


def check():
    if not __debug__:
        raise RuntimeError("Policy checks require Python assertions")
    histories = check_monitor()
    check_composition()
    check_reputation()
    record_cases = check_records()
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
    print(f"PASS: {checks} selection cases; {recovered} bounded service compositions; 4 discovery negative controls; "
          f"{record_cases} record histories; 4 record negative controls; {histories} monitor histories")


if __name__ == "__main__":
    check()
