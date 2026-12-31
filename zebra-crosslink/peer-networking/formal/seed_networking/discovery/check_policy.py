#!/usr/bin/env python3
"""Finite, deterministic functional checks; no node or network access.

This desired-policy model is independent of the Rust implementation. Its
bounded progress claim is conditional on explicit bounded service assumptions.
"""
from dataclasses import replace
from itertools import combinations, permutations, product

from policy_model import Observation, delivered, explore, share_requests, Monitor, observe, Peer, Records, State, record_step, select, step


def check_composition():
    stages = ("offer", "request", "admit", "accept", "authenticate",
              "queue", "select", "complete", "verify")
    checks = 0
    for gaps in product((1, 2), repeat=8):
        complete = [Observation(stage, 1, 2, sum(gaps[:i]),
                                3 if i >= 4 else None, 4 if i >= 5 else None)
                    for i, stage in enumerate(stages)]
        assert delivered(complete, gaps)
        assert not delivered(complete + complete[-1:], gaps)
        assert not delivered(complete, gaps[:-1])
        for i, event in enumerate(complete):
            assert not delivered(complete[:i], gaps)
            assert not delivered(complete[:i] + complete[i+1:], gaps)
            for field in ("peer", "attempt", "session", "record"):
                wrong = replace(event, **{field: 99})
                assert not delivered(complete[:i] + [wrong] + complete[i+1:], gaps)
            if i:
                for at in (event.at + 1, complete[i-1].at - 1):
                    wrong = replace(event, at=at)
                    assert not delivered(complete[:i] + [wrong] + complete[i+1:], gaps)
            # A failed prefix cannot contribute a stage to the next attempt.
            failed = [replace(e, attempt=1) for e in complete[:i]]
            if failed:
                assert not delivered(failed + complete[i:], gaps)
            restart = sum(gaps[:i])  # includes failure detection and retry wait
            retried = [replace(e, at=e.at + restart) for e in complete]
            assert delivered(retried, gaps)
            assert retried[-1].at <= 2 * sum(gaps)
            checks += 1
    assert checks == 2304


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
                expected = {key: item for key, item in expected.items() if now - item[3] < ttl}
                if peer is not None:
                    key = (peer.identity, peer.source)
                    if key in expected or len(expected) < capacity:
                        expected[key] = (now + ttl, peer.address, peer.group, now)
                # Unauthenticated and nonpublic observations must not refresh.
                if event == 5:
                    peer = peers[0]
                elif event == 6:
                    peer = replace(peers[0], public=False)
                state = record_step(state, peer, ttl=ttl, capacity=capacity,
                                    advance=tick, restart=restart,
                                    authenticated=event != 5)
                assert state.now == now
                assert state.observations == frozenset((*key, *item) for key, item in expected.items())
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
    # Only authenticated success replaces the address and refreshes that
    # source. The old source expires independently, even across restart.
    old = record_step(sourced, advance=True)
    moved = replace(first, address=5, group=7)
    assert record_step(old, moved, authenticated=False) == old
    saved = record_step(old, moved)
    saved = record_step(saved, restart=True, advance=True)
    assert saved.observations == {(0, 0, 3, 5, 7, 1)}
    assert not record_step(saved, advance=True).observations
    return cases


def check_window_exposure():
    # One controlled source and one controlled group. Overlap is allowed.
    # Residual exclusions cover missing provenance and unavailable endpoints.
    labels = list(product(range(2), range(2), (False, True)))
    outcomes = [0, 0, 0]
    for window in product(labels, repeat=4):
        exposed = sum(s == 0 for s, _, _ in window) + sum(g == 0 for _, g, _ in window)
        bound = exposed + sum(excluded for _, _, excluded in window)
        usable = any(s and g and not excluded for s, g, excluded in window)
        if bound < len(window):
            assert usable
            outcomes[0] += 1
        elif bound == len(window) and not usable:
            outcomes[1] += 1
        elif usable:
            outcomes[2] += 1  # Sufficient condition need not be necessary.
    assert sum(outcomes) > 0 and all(outcomes)
    return len(labels) ** 4


def check_request_shares():
    # Count grants in contested passes, independently of calendar time.
    cases = 0
    pools = list(product(range(3), repeat=2))
    for history in product(pools, repeat=4):
        for policy in ("recent", "alternate", "split"):
            turns = 0
            contested = []
            for recent, alleged in history:
                a, b, turns = share_requests(recent, alleged, turns, policy)
                assert 0 <= a <= recent and 0 <= b <= alleged
                assert a + b == min(2, recent + alleged)
                assert not recent or a > 0
                if recent >= 2 and alleged:
                    contested.append(b)
                else:
                    assert a == min(2, recent)
                assert turns == len(contested)
                expected = {"recent": 0, "alternate": turns // 2, "split": turns}
                assert sum(contested) == expected[policy]
                if policy == "alternate":
                    assert all(x + y == 1 for x, y in zip(contested, contested[1:]))
            cases += 1
    assert cases == 19683
    # Intervening uncontested passes must not erase an owed turn.
    _, _, turn = share_requests(2, 1, 0, "alternate")
    _, _, turn = share_requests(2, 0, turn, "alternate")
    assert share_requests(2, 1, turn, "alternate")[1] == 1
    assert share_requests(2, 1, 0, "alternate")[1] == 0
    return cases


def check_exploration():
    # The target is available at every selection. All other sources can
    # appear intermittently. This tests source turns, not per-record fairness.
    target = Peer(2, 0, 2)
    others = [Peer(i, i, i) for i in range(2)]
    cases = 0
    for turn, limit, masks in product(range(3), (1, 2), product(range(4), repeat=3)):
        cursor = turn
        grants = []
        for mask in masks:
            tables = [[p] if mask & (1 << i) else [] for i, p in enumerate(others)]
            tables.append([target])
            chosen, cursor = explore(tables, {9: 0}, {2: 99}, cursor, limit)
            assert 1 <= len(chosen) <= limit
            assert len({p.identity for p in chosen}) == len(chosen)
            grants.append(chosen[0])
        assert target in grants
        cases += 1
    assert cases == 384
    # Fixed priority can suppress exploration. Spare capacity should
    # distinguish an unheld group and still prefer reliable representatives.
    tables = [[Peer(0, 0, 0)], [Peer(1, 0, 1)], [Peer(2, 2, 2)], [Peer(3, 3, 3)]]
    assert all(explore(tables, {}, {}, 0, 1)[0][0].source != 2 for _ in range(4))
    selected, cursor = explore(tables, {}, {2: 8, 3: 1}, 0, 2)
    assert [p.identity for p in selected] == [0, 3] and cursor == 1
    assert explore(tables, {}, {}, 0, 0) == ([], 0)
    assert explore([[], []], {}, {}, 1, 2) == ([], 1)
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
    shares = check_request_shares()
    windows = check_window_exposure()
    exploration = check_exploration()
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
    print(f"PASS: {shares} table schedules; {windows} exposure windows; {exploration} exploration histories; {checks} selection cases; {recovered} bounded service compositions; 4 discovery negative controls; "
          f"{record_cases} record histories; 4 record negative controls; {histories} monitor histories")


if __name__ == "__main__":
    check()
