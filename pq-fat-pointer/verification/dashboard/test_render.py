"""Round-trip and integrity tests of the public declaration explorer."""

from __future__ import annotations

from hashlib import sha256
import json
from pathlib import Path
import tempfile
import unittest

from inventory.index import digest
from .render import pack, render, seal_page, write_terms
from .validate import check_page, check_terms, StaticLinks


def sample(name, *, defs=(), types=(), proofs=()) -> dict:
    # The browser must preserve this numeral even when JSON numbers on a
    # JavaScript client would otherwise be rounded to 53 bits of precision.
    kernel = [name, "term", 2**129 + 3, ["λ", "→"]]
    return {"name": name, "kernel": kernel, "kind": "def", "sha256": digest("statement", kernel),
            "module": "Fixture", "line": 12, "private": False, "typeDeps": list(types),
            "valueDeps": list(defs), "proofDeps": list(proofs)}


class Explorer(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.out = Path(tmp.name)
        # Deliberately add recursion, a proof-only edge, an external
        # dependency, a self-reference and a redundant pair of edges.
        self.index = {
            "α": sample("α", types=["Nat", "β"], defs=["α", "β"], proofs=["γ"]),
            "β": sample("β", defs=["α"]),
            "γ": sample("γ", types=["β"]),
        }
        self.uses = {"α": "review", "β": "meaning", "γ": "evidence"}
        write_terms(self.out, self.index, self.uses, size=20)
        self.names = self.out / "names.json"
        self.coords = json.loads(self.names.read_text())
        self.chunk = self.out / "terms" / (self.coords["chunks"][0] + ".json")

    def check(self):
        check_terms(self.out, self.index, self.uses)

    def test_integers_round_trip_and_edges(self):
        self.check()
        self.assertEqual(3, len(self.coords["chunks"]))
        self.assertEqual([[1], [1], [2]], self.coords["edges"][0])
        row = json.loads(self.chunk.read_text())[0]
        self.assertEqual(["β"], row["usedBy"])
        self.assertIn(str(2**129 + 3), row["kernelJson"])

    def test_one_declaration_cannot_disappear(self):
        self.coords["names"].pop()
        self.names.write_text(pack(self.coords))
        with self.assertRaisesRegex(ValueError, "Missing declaration"):
            self.check()

    def test_nonlocal_or_negative_indices_refused(self):
        for n in [-1, 3, None, False]:
            with self.subTest(n=n):
                self.coords["edges"][0][2] = [n]
                self.names.write_text(pack(self.coords))
                with self.assertRaisesRegex(ValueError, "Invalid dependency position"):
                    self.check()

    def test_missing_proof_edge(self):
        self.coords["edges"][0][2].clear()
        self.names.write_text(pack(self.coords))
        with self.assertRaisesRegex(ValueError, "proofDeps graph"):
            self.check()

    def test_wrong_role(self):
        self.uses["α"] = "meaning"
        with self.assertRaisesRegex(ValueError, "Incorrect index"):
            self.check()

    def test_mismatched_chunk_digest(self):
        self.chunk.write_bytes(self.chunk.read_bytes() + b" ")
        with self.assertRaisesRegex(ValueError, "chunk hash"):
            self.check()

    def test_rehashed_but_changed_term(self):
        rows = json.loads(self.chunk.read_text())
        rows[0]["kernelJson"] = "[]"
        raw = pack(rows).encode()
        key = sha256(raw).hexdigest()
        self.coords["chunks"][0] = key
        self.names.write_text(pack(self.coords))
        (self.chunk.parent / (key + ".json")).write_bytes(raw)
        with self.assertRaisesRegex(ValueError, "Exported declaration changed"):
            self.check()

    def test_mixed_releases(self):
        (self.out / "index.html").write_text("<html><head></head></html>")
        (self.out / "register.json").write_text("{}")
        seal_page(self.out)
        check_page(self.out)
        self.names.write_text("{}")
        with self.assertRaisesRegex(ValueError, "names"):
            check_page(self.out)

    def test_partial_receipt_refused(self):
        for record in [{"full": False}, {"full": True, "fresh": ""}]:
            with self.assertRaisesRegex(ValueError, "Publication requires"):
                render({"checked": record}, self.index, self.uses, "", self.out / "not-built")
        self.assertFalse((self.out / "not-built").exists())

    def test_ambiguous_static_section(self):
        page = StaticLinks()
        with self.assertRaisesRegex(ValueError, "Duplicate section"):
            page.feed('<section id="title"></section><p id="title">Again</p>')


if __name__ == "__main__":
    unittest.main()
