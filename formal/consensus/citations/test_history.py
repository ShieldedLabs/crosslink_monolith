"""Check restore anchors and ensure mutations start from valid evidence."""
import contextlib
import io
from pathlib import Path
import sys
import unittest
from unittest.mock import patch, call

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from citations.history_check import H, ZERO, check, root
from citations import history_verify as verify

G, B, T, S = (c * 64 for c in '1234')

def restore(block, count=0, leaf='-', claimed=None):
    return f'Restore {block} {count} {leaf} {claimed or root("PoW", [])}\n'

def cited_block():
    leaf = (bytes.fromhex(T) + (1).to_bytes(8, 'little')
            + (1 << 31).to_bytes(4, 'little') + b'\x01' + bytes(31)
            + bytes.fromhex(S)).hex()
    claimed = root('PoW', [leaf])
    crosslink = H(b'ZcashCLHistoryV1', bytes.fromhex(claimed), ZERO)
    commitment = H(b'ZcashBlockCommit', ZERO, ZERO, crosslink).hex()
    row = f'PoW 1 {B} {G} {T}:1:0:{S} {T} {S} 0 1 {leaf} {claimed} {ZERO.hex()} {ZERO.hex()} {commitment}\n'
    return row, leaf, claimed

class HistoryTests(unittest.TestCase):
    def test_genesis_requires_an_explicit_correct_anchor(self):
        rows = 'PointerHistory 1\n' + restore(G)
        for anchor in (None, B):
            with self.subTest(anchor=anchor), self.assertRaisesRegex(ValueError, 'unknown restored'):
                check(rows, genesis=anchor)
        self.assertEqual(check(rows, genesis=G), 1)

    def test_empty_genesis_cannot_claim_another_frontier(self):
        for row in (restore(G, count=1), restore(G, leaf=T), restore(G, claimed=T)):
            with self.subTest(row=row), self.assertRaisesRegex(ValueError, 'wrong restored'):
                check(row, genesis=G)

    def test_unknown_restore_is_rejected_even_with_an_empty_root(self):
        with self.assertRaisesRegex(ValueError, 'unknown restored'):
            check(restore(G) + restore(B), genesis=G)

    def test_restore_checks_the_exact_retained_leaf(self):
        row, leaf, claimed = cited_block()
        self.assertEqual(check(row + restore(B, 1, leaf, claimed), genesis=G), 2)
        for altered in ('-', '00' * 108):
            with self.subTest(leaf=altered), self.assertRaisesRegex(ValueError, 'wrong restored'):
                check(row + restore(B, 1, altered, claimed), genesis=G)

    def test_invalid_genesis_anchor_is_rejected(self):
        for anchor in ('', 'x' * 64, 'A' * 64, '0' * 63):
            with self.subTest(anchor=anchor), self.assertRaises(ValueError):
                check(restore(G), genesis=anchor)

    def test_controls_require_the_unmodified_trace_to_pass(self):
        row, _, _ = cited_block()
        rows = row + restore(T)
        with (patch.object(verify, 'REGTEST_GENESIS', G),
              patch.object(verify, 'capture_history', return_value=rows),
              patch.object(verify, 'check', wraps=check) as calls):
            with self.assertRaisesRegex(ValueError, 'unknown restored'):
                verify.controls()
            self.assertEqual(calls.call_count, 1)

    def test_controls_reject_three_mutations_of_a_valid_trace(self):
        row, leaf, claimed = cited_block()
        rows = row + restore(B, 1, leaf, claimed)
        with (patch.object(verify, 'REGTEST_GENESIS', G),
              patch.object(verify, 'capture_history', return_value=rows),
              contextlib.redirect_stdout(io.StringIO()) as output):
            verify.controls()
        self.assertEqual(output.getvalue().count('mutation rejected'), 3)


class SceneSelectionTests(unittest.TestCase):
    def test_selected_scene_does_not_run_the_other_scenes(self):
        with (patch.object(verify, "capture_history", return_value="fixture") as capture,
              patch.object(verify, "check", return_value=1),
              contextlib.redirect_stdout(io.StringIO())):
            verify.nodes(verify.SCENES[1])
        capture.assert_called_once_with(verify.SCENES[1])

    def test_default_node_mode_preserves_all_scenarios(self):
        with (patch.object(verify, "capture_history", return_value="fixture") as capture,
              patch.object(verify, "check", return_value=1),
              contextlib.redirect_stdout(io.StringIO())):
            verify.nodes()
        self.assertEqual(capture.call_args_list, [call(name) for name in verify.SCENES])
