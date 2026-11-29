#!/usr/bin/env python3
"""Finite helper equivalence/negative fixtures and exact grouped-branch coverage."""
from __future__ import annotations
import itertools
import sys
sys.dont_write_bytecode = True
from detail_refinement_decompose import SOURCE, ACTIONS, digest
from detail_refinement_constructive_prepare import prepare
from detail_refinement_pointwise_prepare import pointwise
from detail_refinement_groups_prepare import group, GROUPS
from detail_refinement_compact_test import UNIVERSE, FAULTY, SLOTS


def block(text, signature):
    start = text.index(signature)
    end = text.index("\n(*", start)
    annotation = text[text.rfind("(*", 0, start):start]
    return text[start:end].rstrip(), annotation


def main():
    raw = SOURCE.read_bytes()
    before, after = prepare(raw).decode(), pointwise(raw).decode()
    reverse = after
    for signature, reference in [
        ("project(ns_1196, ss_1196) ==", "DRReferenceProject(ns_1196, ss_1196) =="),
        ("structuralAt(ns_742, ss_742, hs_742) ==", "DRReferenceStructure(ns_742, ss_742, hs_742) =="),
    ]:
        old, annotation = block(before, signature)
        new, _ = block(after, signature)
        copied, copied_annotation = block(after, reference)
        assert copied.replace(reference, signature, 1) == old
        assert annotation == copied_annotation
        combined = new + "\n\n" + annotation + copied
        assert reverse.count(combined) == 1
        reverse = reverse.replace(combined, old)
    assert reverse == before
    print("PASS exact inverse edits and byte-identical copied reference predicates; all actions/kernelNext unchanged")
    cases, false_cases = 0, 0
    for slot in SLOTS:
        for bits in itertools.product((False, True), repeat=3):
            ss = FAULTY | frozenset((*slot, v) for v in range(3) if bits[v])
            present = {v for p, r, k, v in ss if (p, r, k) == slot}
            original = len(present) <= 1
            rewritten = all(not((*slot, v) in ss and (*slot, w) in ss) or v == w
                            for v in range(3) for w in range(3))
            assert original == rewritten
            cases += 1
            false_cases += not original
    assert cases == 64 and false_cases == 32
    print("PASS 64 signOnce membership cases, including 32 equivocation-rejection controls")
    for ss in [set(), set(UNIVERSE)] + [{v} for v in UNIVERSE]:
        for kind in (1, 2):
            original = {(p, r, v) for p, r, k, v in ss if k == kind}
            rewritten = {(p, r, v) for p, r, v in itertools.product(range(4), range(2), range(3))
                         if (p, r, kind, v) in ss}
            assert original == rewritten
    print("PASS each of 56 history atoms plus empty/full histories, both projected vote kinds")
    bad = {(0, 2, 1, 1)}
    assert not bad <= UNIVERSE
    # Shows why the declared typing premise is essential, not silently dropped.
    assert {(p, r, v) for p, r, k, v in bad if k == 1} != set()
    print("PASS outside-domain control is excluded by original typing")
    for data in (prepare(raw), pointwise(raw)):
        grouped = group(data)
        prefix, terminal, _ = data.decode().rsplit("\n", 2)
        assert grouped.decode().startswith(prefix + "\n")
        assert grouped.decode().endswith(terminal + "\n")
        assert sum(len(v) for v in GROUPS.values()) == len(ACTIONS) == 18
        assert {a for v in GROUPS.values() for a in v} == set(ACTIONS)
    print("PASS disjoint exact 8/4/6 grouping covers every original alternative, including arbitraryFrame")
    print("OUTPUT_SHA256=" + digest(after.encode()))


if __name__ == "__main__":
    main()
