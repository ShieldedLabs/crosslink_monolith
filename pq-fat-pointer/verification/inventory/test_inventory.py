"""Exercise the real exporter against fresh modules with controlled source changes."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from index import inventory


FORMAL = Path(__file__).resolve().parents[2] / "formal"
SOURCE = """module
public section
namespace Example

structure Roster where
  stake : Nat

private def strict (n : Nat) : Prop := 3 * n > 2
def valid (r : Roster) := strict r.stake
theorem keep (b : Roster) : valid b → valid b := fun h => h
theorem approved (b : Roster) : valid b → valid b := by
  exact fun h => h

opaque word : Nat := 3
axiom fixture : True
theorem depends : True := fixture

end Example
"""


def compile_source(source: str, **extra: str) -> str:
    """Only this disposable fixture imports an extra axiom. No project artifact is used."""
    env = dict(os.environ, LEAN_ABORT_ON_PANIC="1", ELAN_TOOLCHAIN=(FORMAL / "lean-toolchain").read_text().strip())
    lean = subprocess.check_output(
        ["elan", "which", "lean"], cwd=FORMAL, env=env, text=True
    ).strip()
    with tempfile.TemporaryDirectory() as folder:
        env["LEAN_PATH"] = folder
        sources = {"Example": source, **extra}
        for name, text in sources.items():
            (Path(folder) / f"{name}.lean").write_text(text, encoding="utf-8")
            subprocess.run(
                [lean, "-o", f"{name}.olean", f"{name}.lean"], cwd=folder, env=env, check=True
            )
        return subprocess.check_output(
            [lean, "-t0", "--run", FORMAL / "DeclarationExport.lean", *sources],
            cwd=folder, env=env, text=True, stderr=subprocess.STDOUT,
        )


def rows(text: str, **kwargs) -> dict[str, dict]:
    return {r["name"]: r for r in inventory(text.splitlines(), **kwargs)}


class TestInventory(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.text = compile_source(SOURCE)
        cls.base = rows(cls.text)
        cls.edited = rows(compile_source(
            SOURCE.replace("> 2", "≥ 2")
            .replace("  exact fun h => h", "  exact keep b")
            .replace("stake : Nat", "stake : Nat\n  extra : Bool")
            .replace("opaque word : Nat := 3", "opaque word : Nat := 4")
        ))

    def test_observable_statement_and_hidden_definition(self):
        claim = self.base["Example.approved"]
        self.assertIn("Example.valid", claim["typeDeps"])
        self.assertIn("Example.valid", claim["type"])
        self.assertEqual(claim["line"], 11)
        self.assertIsNone(claim["value"])
        self.assertIn("Example.Roster.mk", self.base["Example.Roster"]["valueDeps"])
        self.assertNotEqual(
            self.base["Example.Roster.mk"]["sha256"], self.edited["Example.Roster.mk"]["sha256"]
        )
        name, = (n for n in self.base["Example.valid"]["valueDeps"] if n.endswith(".strict"))
        self.assertTrue(self.base[name]["private"])
        self.assertNotEqual(self.base[name]["sha256"], self.edited[name]["sha256"])
        self.assertEqual(self.base["Example.word"]["kind"], "opaque")
        self.assertNotEqual(self.base["Example.word"]["sha256"], self.edited["Example.word"]["sha256"])
        self.assertEqual(self.base["Example.depends"]["axioms"], ["Example.fixture"])

    def test_proof_is_separate_from_theorem_type(self):
        a, b = self.base["Example.approved"], self.edited["Example.approved"]
        self.assertEqual(a["sha256"], b["sha256"])
        self.assertEqual(a["axioms"], b["axioms"])
        self.assertNotEqual(a["proofSha256"], b["proofSha256"])
        self.assertIn("Example.keep", b["proofDeps"])
        self.assertNotIn("Example.keep", b["typeDeps"])

    def test_full_terms_identical_hashes(self):
        full = rows(self.text, include_terms=True, modules=["Example"])
        for name, row in full.items():
            term = row.pop("kernel")
            self.assertEqual(row["kind"], term[1])
            self.assertTrue(term[5][1])  # The type's graph is never empty.
            self.assertEqual(self.base[name], row)

    def test_generated_equation_keeps_both_origins(self):
        source = "module\n@[expose] public def score (n : Nat) := n + 1\n"
        helper = """module
public import Example
public theorem NAME (n : Nat) : score n = n + 1 := by simp only [score]
"""
        text = compile_source(
            source, RightUse=helper.replace("NAME", "rightUse"),
            LeftUse=helper.replace("NAME", "leftUse"),
        )
        by_name = rows(text, modules=["Example", "LeftUse", "RightUse"])
        shared = by_name["score.eq_1"]
        self.assertEqual(shared["module"], "LeftUse")
        self.assertEqual(shared["alsoIn"], ["RightUse"])
        self.assertEqual(shared["equationFor"], "score")
        self.assertEqual(by_name["score"]["module"], "Example")

        # Dropping a use must no longer agree with the module count trailer.
        stream = [json.loads(line) for line in text.splitlines()]
        entry, = (r for r in stream if r.get("name") == "score.eq_1")
        entry.pop("alsoIn")
        entry.pop("equationFor")
        with self.assertRaisesRegex(ValueError, "incomplete"):
            inventory(map(json.dumps, stream))

    def test_congruence_helper_preserves_origins_and_kind(self):
        source = "module\n@[expose] public def score (n : Nat) := n + 1\n"
        helper = """module
public import Example
public theorem NAME (n m : Nat) (h : n = m) : score n = score m := score.congr_simp n m h
"""
        text = compile_source(
            source, LeftUse=helper.replace("NAME", "leftUse"),
            RightUse=helper.replace("NAME", "rightUse"),
        )
        shared = rows(text)["score.congr_simp"]
        self.assertEqual(shared["module"], "LeftUse")
        self.assertEqual(shared["alsoIn"], ["RightUse"])
        self.assertEqual(shared["congruenceFor"], "score")
        self.assertNotIn("equationFor", shared)
        for replacement in ({"equationFor": "score"}, {"line": 5}, {"congruenceFor": "other"}):
            stream = [json.loads(line) for line in text.splitlines()]
            entry, = (r for r in stream if r.get("name") == "score.congr_simp")
            entry.update(replacement)
            with self.assertRaisesRegex(ValueError, "invalid shared"):
                inventory(map(json.dumps, stream))

    def test_ordinary_duplicate_theorem_fails_even_when_the_proofs_match(self):
        clash = "module\npublic theorem clash : True := True.intro\n"
        with self.assertRaises(subprocess.CalledProcessError) as result:
            compile_source(clash, Other=clash)
        self.assertIn("Unexpected duplicate clash", result.exception.output)

    def test_incomplete_stream_rejected(self):
        lines = self.text.splitlines()
        with self.assertRaisesRegex(ValueError, "incomplete"):
            inventory(lines[:-1])
        with self.assertRaisesRegex(ValueError, "duplicate declaration"):
            inventory(lines[:1] + lines)
        with self.assertRaisesRegex(ValueError, "requested module"):
            inventory(lines, modules=["Example", "Missing"])
        with self.assertRaisesRegex(ValueError, "dependencies"):
            row = json.loads(lines[0])
            row["typeDeps"].append("Example.Missing")
            inventory([json.dumps(row)] + lines[1:])


if __name__ == "__main__":
    unittest.main()
