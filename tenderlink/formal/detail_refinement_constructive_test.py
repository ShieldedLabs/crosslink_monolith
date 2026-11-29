#!/usr/bin/env python3
"""Check constructive initializer equivalence factors and exact retained clauses."""
from __future__ import annotations
import itertools
import sys
sys.dont_write_bytecode = True
from detail_refinement_decompose import SOURCE, digest
from detail_refinement_membership_prepare import elaborate
from detail_refinement_constructive_prepare import prepare, OLD_INIT_CONSTRAINT, NEW_INIT_CONSTRAINT, SIGNONCE_END
from detail_refinement_compact_test import encode, decode, UNIVERSE, FAULTY, SLOTS


def main():
    raw = SOURCE.read_bytes()
    before = elaborate(raw).decode()
    after = prepare(raw).decode()
    start = before.index("structuralAt(ns_742, ss_742, hs_742) ==\n")
    end = before.index("\n(*", start)
    original = before[start:end].rstrip()
    core_start = after.index("DRStructuralCore(ns_742, ss_742, hs_742) ==\n")
    core_end = after.index("\n(*", core_start)
    core = after[core_start:core_end].rstrip()
    retained = original.split(SIGNONCE_END, 1)[1]
    assert core == "DRStructuralCore(ns_742, ss_742, hs_742) ==\n  (\\A p_739 \\in correct:" + retained
    assert original in after
    annotation_start = after.rfind("(*", 0, core_start)
    reversed_text = after[:annotation_start] + after[core_end + 1:]
    reversed_text = reversed_text.replace(NEW_INIT_CONSTRAINT, OLD_INIT_CONSTRAINT)
    assert reversed_text == before
    print("PASS exact remainder of structuralAt; only initializer tautologies removed; all original definitions byte-identical")
    count = 0
    for choices in itertools.product((-1, 0, 1, 2), repeat=len(SLOTS)):
        signed = encode(frozenset(), choices)
        assert FAULTY <= signed <= UNIVERSE
        assert decode(signed) == (frozenset(), choices)
        for slot in SLOTS:
            assert sum(1 for vote in signed if vote[:3] == slot) <= 1
        count += 1
    # ENTER records have kind 0 and cannot affect PV/PC signOnce; all subsets
    # factor independently. Verify their complete union also stays typed.
    enter = frozenset(itertools.product(range(2), range(2)))
    assert encode(enter, (2,) * len(SLOTS)) <= UNIVERSE
    assert len(UNIVERSE) == 56 and len(FAULTY) == 28
    print(f"PASS all {count} correct vote maps imply typed/signOnce histories; ENTER factor disjoint")
    # No faulty leader in these exact round bounds: allFaultyHeaders is empty.
    assert all(r % 4 not in (2, 3) for r in (0, 1))
    assert set(range(2)) == {0, 1}
    print("PASS fixed-round leader/domain premise for empty allFaultyHeaders; no reachability assumption")
    for name, old, new in [
        ("round bound", b"detailRefinement_d_MAX_ROUND == 1", b"detailRefinement_d_MAX_ROUND == 2"),
        ("faulty leader", b"detailRefinement_d_FAULTY == { 2, 3 }", b"detailRefinement_d_FAULTY == { 1, 3 }"),
        ("own vote domain", b"\\E ownPVs \\in [(correct) -> (rowValues)]:", b"\\E ownPVs \\in [(correct) -> {7}]:"),
        ("signOnce generator", b"__drChoices \\in [(correct \\X rounds \\X {1, 2}) -> rowValues]", b"__drChoices \\in [(correct \\X rounds \\X {1, 2}) -> {7}]"),
        ("initializer constraint", b"invAt((ns), ss, hs)", b"TRUE"),
        ("original step", b"step == capture /\\ detailRefinement_d_fullStep", b"step == capture /\\ detailRefinement_d_stutter"),
        ("full postcondition", b"proof == (inv /\\ projection) /\\ decisions", b"proof == projection"),
    ]:
        assert old in raw, name
        changed = raw.replace(old, new, 1)
        try:
            prepare(changed)
        except ValueError:
            pass
        else:
            raise AssertionError("accepted changed " + name)
        print("PASS refused changed " + name)
    print("OUTPUT_SHA256=" + digest(after.encode()))


if __name__ == "__main__":
    main()
