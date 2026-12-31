#!/usr/bin/env python3
"""Encoding fixtures, not protocol preservation or compilation correctness proofs."""
from __future__ import annotations

import re
import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True
from detail_refinement_decompose import ACTIONS, POSTS, SOURCE, digest, transform, write_fresh


def main():
    raw = SOURCE.read_bytes()
    out = transform(raw)
    old_prefix, terminal, _ = raw.decode().rsplit("\n", 2)
    assert out.decode().startswith(old_prefix + "\n")
    assert len(re.findall(r"^={4,}$", out.decode(), flags=re.M)) == 1
    assert out.decode().endswith(terminal + "\n")
    assert out.decode()[len(old_prefix) + 1:].startswith("\n\\* Additive")
    print("PASS original prefix byte-identical; exactly one final terminator, additions inside module")
    assert len(ACTIONS) == 18 and len(POSTS) == 5
    for name, action in ACTIONS.items():
        expected = f"DR{name} ==\n  /\\ capture\n  /\\ didStep' := TRUE\n  /\\ ({action})"
        assert out.decode().count(expected) == 1
        assert not any(p in action for p in ("invAt", "projection", "decisions", "proof"))
    for name, predicate in POSTS.items():
        assert f"DR{name}Post == (IF didStep THEN ({predicate}) ELSE TRUE) = TRUE" in out.decode()
    print("PASS 18 action wrappers, capture and unconditional didStep, no safety/postcondition guards")
    # Each top-level source action alternative is accounted for. Packet wrapper
    # equivalence still relies on existential-disjunction distribution as documented.
    source = (SOURCE.parents[2] / "engine.qnt").read_text()
    structured = source.split("  action step = {", 1)[1].split("  action arbitraryFrame", 1)[0]
    expected = ["publish", "castPV", "castPV", "polka", "nilPC", "timeoutRound", "pinRow", "decide",
                "recover", "validate", "validatePending", "deliverCertificate", "receiveVotes", "receiveVotes",
                "deliverHeader", "receiveDecision"]
    actual = re.findall(r"\b(publish|castPV|polka|nilPC|timeoutRound|pinRow|decide|recover|validate|validatePending|deliverCertificate|receiveVotes|deliverHeader|receiveDecision)\(", structured)
    assert actual == expected
    assert re.search(r"\bstutter,", structured)
    assert "action fullStep = any { step, arbitraryFrame }" in source
    for token in (b"proof == (inv /\\ projection) /\\ decisions", b"optimizedInit == arbitraryInit /\\ didStep = FALSE"):
        assert token in raw
        try:
            transform(raw.replace(token, token + b" /\\ FALSE", 1))
        except ValueError:
            pass
        else:
            raise AssertionError("accepted modified frozen input")
    print("PASS source alternative inventory and changed action/initializer/postcondition input rejection")
    with tempfile.TemporaryDirectory(prefix="followup-detail-tests-", dir=SOURCE.parents[1]) as tmp:
        path = Path(tmp) / "artifact.tla"
        write_fresh(path, out)
        write_fresh(path, out)
        assert path.read_bytes() == out
        path.write_bytes(b"preserve this\n")
        try:
            write_fresh(path, out)
        except ValueError:
            pass
        else:
            raise AssertionError("overwrote changed output")
        assert path.read_bytes() == b"preserve this\n"
    print("PASS idempotency and changed-output refusal; temporary fixtures removed")
    print("OUTPUT_SHA256=" + digest(out))


if __name__ == "__main__":
    main()
