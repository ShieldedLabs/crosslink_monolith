#!/usr/bin/env python3
"""Factored finite-domain fixtures, not an exhaustive full-state proof."""
from __future__ import annotations
import itertools
import sys
sys.dont_write_bytecode = True
from detail_refinement_decompose import SOURCE, transform, digest
from detail_refinement_membership_prepare import elaborate, REWRITES

WEIGHTS = (3, 3, 1, 1)
UNIVERSE = {(p, r, k, v) for p in range(4) for r in range(2)
            for k, v in [(0, 0)] + list(itertools.product((1, 2), range(3)))}


def original_cert(ss, r, k, v):
    signers = {p for p, sr, sk, sv in ss if (sr, sk, sv) == (r, k, v)}
    return 3 * sum(WEIGHTS[p] for p in signers) > 2 * sum(WEIGHTS)


def membership_cert(ss, r, k, v):
    return 3 * sum(WEIGHTS[p] if (p, r, k, v) in ss else 0 for p in range(4)) > 16


def main():
    raw = SOURCE.read_bytes()
    out = elaborate(raw)
    reverse = out.decode()
    for old, new in reversed(REWRITES):
        assert reverse.count(new) == 1
        reverse = reverse.replace(new, old)
    assert reverse.encode() == transform(raw)
    print("PASS exact inverse replacement; original action guards and all other bytes unchanged")
    cases = 0
    # Certificates depend only on the four membership bits of the named tuple;
    # records of other tuples do not contribute. Exhaust those bits independently.
    for r, k, v in itertools.product(range(2), (1, 2), range(3)):
        target = {(p, r, k, v) for p in range(4)}
        for bits in itertools.product((False, True), repeat=4):
            ss = {(p, r, k, v) for p in range(4) if bits[p]}
            for irrelevant in (set(), UNIVERSE - target):
                assert original_cert(ss | irrelevant, r, k, v) == membership_cert(ss | irrelevant, r, k, v)
                cases += 1
    assert original_cert({(0, 0, 1, 1), (1, 0, 1, 1)}, 0, 1, 1)
    assert not original_cert({(0, 0, 1, 1), (2, 0, 1, 1), (3, 0, 1, 1)}, 0, 1, 1)
    print(f"PASS {cases} certificate membership cases, including nil/both nonnil IDs and strict threshold controls")
    # Product-subset bijection is elementwise, not a sampling completeness claim.
    for record in UNIVERSE:
        for a, b in itertools.product((False, True), repeat=2):
            e0, e1 = ({record} if a else set()), ({record} if b else set())
            original = {(0, x) for x in e0} | {(1, x) for x in e1}
            assert {x for p, x in original if p == 0} == e0
            assert {x for p, x in original if p == 1} == e1
    for original in (set(), {(p, x) for p in (0, 1) for x in UNIVERSE}):
        e0 = {x for p, x in original if p == 0}
        e1 = {x for p, x in original if p == 1}
        assert original == {(0, x) for x in e0} | {(1, x) for x in e1}
    print("PASS 224 elementwise ENTRY inverse cases plus empty/full histories; complete-domain argument is in report")
    try:
        elaborate(raw.replace(b"detailRefinement_d_MAX_ROUND == 1", b"detailRefinement_d_MAX_ROUND == 2"))
    except ValueError:
        pass
    else:
        raise AssertionError("changed domain accepted")
    print("PASS changed finite-domain input refusal")
    print("OUTPUT_SHA256=" + digest(out))


if __name__ == "__main__":
    main()
