"""Check pointer-history transitions and required scenario evidence."""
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

def leaf_at(height, signature=S, bitmap=1):
    return (bytes.fromhex(T) + height.to_bytes(8, 'little')
            + (1 << 31).to_bytes(4, 'little') + bitmap.to_bytes(32, 'little')
            + bytes.fromhex(signature)).hex()

def pow_record(block, parent, leaf, before=(), height=1):
    """Build consistent hashes without enforcing citation order."""
    after = list(before)
    if leaf != '-' and (not after or after[-1] != leaf):
        after.append(leaf)
    claimed = root('PoW', after)
    crosslink = H(b'ZcashCLHistoryV1', bytes.fromhex(claimed), ZERO)
    commitment = H(b'ZcashBlockCommit', ZERO, ZERO, crosslink).hex()
    if leaf == '-':
        pointer, signature, signers = '-', '-', '-'
    else:
        raw = bytes.fromhex(leaf)
        signature = raw[76:].hex()
        pointer = f'{raw[:32].hex()}:{int.from_bytes(raw[32:40], "little")}:0:{signature}'
        bitmap = int.from_bytes(raw[44:76], 'little')
        signers = ','.join(str(i) for i in range(256) if bitmap & (1 << i))
    row = f'PoW {height} {block} {parent} {pointer} {T} {signature} {signers} {len(after)} {leaf} {claimed} {ZERO.hex()} {ZERO.hex()} {commitment}\n'
    return row, after, claimed

def cited_block():
    leaf = leaf_at(1)
    row, _, claimed = pow_record(B, G, leaf)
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
              patch.object(verify, 'coverage'),
              contextlib.redirect_stdout(io.StringIO()) as output):
            verify.controls()
        self.assertEqual(output.getvalue().count('mutation rejected'), 3)


class SceneSelectionTests(unittest.TestCase):
    def test_selected_scene_does_not_run_the_other_scenes(self):
        with (patch.object(verify, "capture_history", return_value="fixture") as capture,
              patch.object(verify, "check", return_value=1),
              patch.object(verify, "coverage"),
              contextlib.redirect_stdout(io.StringIO())):
            verify.nodes(verify.SCENES[1])
        capture.assert_called_once_with(verify.SCENES[1])

    def test_default_node_mode_preserves_all_scenarios(self):
        with (patch.object(verify, "capture_history", return_value="fixture") as capture,
              patch.object(verify, "check", return_value=1),
              patch.object(verify, "coverage"),
              contextlib.redirect_stdout(io.StringIO())):
            verify.nodes()
        self.assertEqual(capture.call_args_list, [call(name) for name in verify.SCENES])


class PoWStepTests(unittest.TestCase):
    def pair(self, first, second):
        a, before, _ = pow_record(B, G, first)
        b, _, _ = pow_record('5' * 64, B, second, before, height=2)
        return a + b

    def test_same_height_certificate_change_is_rejected_with_consistent_roots(self):
        rows = self.pair(leaf_at(1), leaf_at(1, '6' * 64, 2))
        with self.assertRaisesRegex(ValueError, 'advance cited height'):
            check(rows, genesis=G)

    def test_regression_is_rejected_with_consistent_roots(self):
        with self.assertRaisesRegex(ValueError, 'advance cited height'):
            check(self.pair(leaf_at(2), leaf_at(1)), genesis=G)

    def test_null_after_a_citation_is_rejected(self):
        with self.assertRaisesRegex(ValueError, 'null citation'):
            check(self.pair(leaf_at(1), '-'), genesis=G)

    def test_exact_repeat_preserves_the_history(self):
        leaf = leaf_at(1)
        self.assertEqual(check(self.pair(leaf, leaf), genesis=G), 2)

    def test_advancing_can_skip_uncited_heights(self):
        self.assertEqual(check(self.pair(leaf_at(1), leaf_at(3)), genesis=G), 2)

    def test_high_height_bytes_cannot_be_ignored(self):
        row, _, _ = pow_record(B, G, leaf_at((1 << 32) + 1))
        fields = row.split()
        fields[4] = fields[4].replace(':4294967297:', ':1:')
        with self.assertRaisesRegex(ValueError, 'wrong cited height'):
            check(' '.join(fields), genesis=G)

    def test_alternative_certificates_are_allowed_on_sibling_branches(self):
        a, _, ar = pow_record(B, G, leaf_at(1))
        b, _, br = pow_record('5' * 64, G, leaf_at(1, '6' * 64, 2))
        self.assertNotEqual(ar, br)
        self.assertEqual(check(a+b, genesis=G), 2)


def bft_record(leaf, before=(), height=None):
    after = list(before)
    if leaf != '-' and (not after or after[-1] != leaf):
        after.append(leaf)
    claimed = root('BFT', after)
    if leaf == '-':
        pointer, signature, signers = '-', '-', '-'
        height = 0 if height is None else height
    else:
        raw = bytes.fromhex(leaf)
        cited = int.from_bytes(raw[32:40], 'little')
        height = cited + 1 if height is None else height
        signature = raw[76:].hex()
        pointer = f'{raw[:32].hex()}:{cited}:0:{signature}'
        signers = '0'
    return f'BFT {height} {B} {G} 3 {pointer} {T} {signature} {signers} {len(after)} {leaf} {claimed} {claimed}\n', after


class BFTStepTests(unittest.TestCase):
    def pair(self, first, second):
        a, before = bft_record(first)
        b, _ = bft_record(second, before)
        return a + b

    def test_consecutive_predecessors_are_accepted(self):
        self.assertEqual(check(self.pair(leaf_at(0), leaf_at(1))), 2)

    def test_duplicate_observation_is_not_an_append(self):
        self.assertEqual(check(self.pair(leaf_at(1), leaf_at(1))), 2)

    def test_skipped_predecessor_is_rejected_with_consistent_roots(self):
        with self.assertRaisesRegex(ValueError, 'exactly one height'):
            check(self.pair(leaf_at(0), leaf_at(2)))

    def test_changed_same_height_predecessor_is_rejected(self):
        with self.assertRaisesRegex(ValueError, 'exactly one height'):
            check(self.pair(leaf_at(1), leaf_at(1, '6' * 64, 2)))

    def test_null_predecessor_is_only_allowed_for_genesis(self):
        row, _ = bft_record('-')
        self.assertEqual(check(row), 1)
        for invalid in (bft_record('-', height=1)[0], self.pair(leaf_at(0), '-')):
            with self.subTest(invalid=invalid), self.assertRaisesRegex(ValueError, 'missing BFT predecessor'):
                check(invalid)

    def test_predecessor_belongs_to_the_previous_height(self):
        row, _ = bft_record(leaf_at(1), height=5)
        with self.assertRaisesRegex(ValueError, 'wrong BFT leaf'):
            check(row)


class CoverageTests(unittest.TestCase):
    def reorg_rows(self):
        a, _, _ = pow_record(B, G, leaf_at(1))
        b, history, br = pow_record('5' * 64, G, leaf_at(1, '6' * 64, 2))
        c, advanced, _ = pow_record('7' * 64, '5' * 64, leaf_at(2), history)
        tfc1, bft = bft_record(leaf_at(0))
        tfc2, _ = bft_record(leaf_at(1), bft)
        resumed, _, _ = pow_record('8' * 64, '7' * 64, leaf_at(2), advanced)
        return a, b, c, tfc1, tfc2, restore('5' * 64, 1, history[-1], br), resumed

    def test_reorg_capture_includes_each_required_class(self):
        rows = ''.join(self.reorg_rows())
        self.assertEqual(check(rows, genesis=G), 7)
        facts = verify.coverage(rows, verify.SCENES[0])
        self.assertIn('alternative sibling certificates', facts)
        self.assertIn('new descendant after restore', facts)

    def test_valid_prefix_cannot_pass_the_full_node_scenario(self):
        rows = ''.join(self.reorg_rows()[:3])
        self.assertEqual(check(rows, genesis=G), 3)
        with (patch.object(verify, 'REGTEST_GENESIS', G),
              patch.object(verify, 'capture_history', return_value=rows),
              self.assertRaisesRegex(verify.IncompleteEvidence, 'BFT successor')):
            verify.nodes(verify.SCENES[0])

    def test_mutation_controls_cannot_pass_on_an_incomplete_capture(self):
        rows = ''.join(self.reorg_rows()[:3])
        with (patch.object(verify, 'REGTEST_GENESIS', G),
              patch.object(verify, 'capture_history', return_value=rows),
              patch.object(verify, 'check', wraps=check) as calls,
              self.assertRaises(verify.IncompleteEvidence)):
            verify.controls()
        self.assertEqual(calls.call_count, 1)

    def test_removing_each_late_class_is_incomplete(self):
        parts = self.reorg_rows()
        for omit in (0, 4, 5, 6):
            rows = ''.join(part for i, part in enumerate(parts) if i != omit)
            # A missing sibling, BFT successor, restart or resumed child can leave
            # individually valid records while omitting a required scenario class.
            self.assertGreater(check(rows, genesis=G), 0)
            with self.subTest(omit=omit), self.assertRaises(verify.IncompleteEvidence):
                verify.coverage(rows, verify.SCENES[0])

    def test_restart_without_a_new_descendant_is_incomplete(self):
        parts = self.reorg_rows()
        rows = ''.join(parts[:-1]) + parts[2]
        self.assertGreater(check(rows, genesis=G), 0)
        with self.assertRaisesRegex(verify.IncompleteEvidence, 'new descendant'):
            verify.coverage(rows, verify.SCENES[0])

    def test_skip_scene_requires_its_own_witnesses(self):
        first, history, _ = pow_record(B, G, leaf_at(0))
        second, history, claimed = pow_record('5' * 64, B, leaf_at(2), history)
        tfc1, bft = bft_record(leaf_at(0))
        tfc2, _ = bft_record(leaf_at(1), bft)
        rows = first + second + tfc1 + tfc2 + restore('5' * 64, 2, history[-1], claimed)
        self.assertGreater(check(rows, genesis=G), 0)
        self.assertIn('PoW skips an uncited TFC', verify.coverage(rows, verify.SCENES[1]))
        with self.assertRaisesRegex(verify.IncompleteEvidence, 'restore'):
            verify.coverage(first + second + tfc1 + tfc2, verify.SCENES[1])

    def test_repeat_scene_requires_two_distinct_child_blocks(self):
        leaf = leaf_at(1)
        first, history, _ = pow_record(B, G, leaf)
        second, _, _ = pow_record('5' * 64, B, leaf, history)
        third, _, _ = pow_record('6' * 64, '5' * 64, leaf, history)
        rows = first + second + third
        self.assertEqual(check(rows, genesis=G), 3)
        self.assertIn('two exact repeats', verify.coverage(rows, verify.SCENES[2]))
        with self.assertRaises(verify.IncompleteEvidence):
            verify.coverage(first + second + second, verify.SCENES[2])

    def test_empty_captures_never_satisfy_scenario_coverage(self):
        for scene_name in verify.SCENES:
            with self.subTest(scene=scene_name), self.assertRaises(verify.IncompleteEvidence):
                verify.coverage('', scene_name)
