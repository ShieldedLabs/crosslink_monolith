"""An RPC lookup spanning a reorg has no legal instant for an A block with B's marker."""

from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from check import check_rows
from wallet import rpc, wallet_rows

G, A, B, X, Y = (s * 64 for s in "012ab")
FLAGS = "- false false - false false false -"
WRITER = (f"BftFinality 2 99 3\nBoot | {G} - {FLAGS}\n"
          f"Commit {A} {G} - - | {A} - {FLAGS}\n"
          f"Commit {B} {G} - - | {B} {B} {FLAGS}\n")
STORE = f"1 Load -\n2 Synced 1:{B}\n3 Cache 1:{B}\n4 Notify 1:{B}\n"
START = f'Wallet 1\nCommit {A} {G} {X}\nBeginTx ["{X}"]\nCommit {B} {G} {Y}\n'
CALL = f'Rpc get_tfl_tx_finality_from_hash ["{X}"] '
RACE = START + f'Tx {X} {A} 1:{B} 1 1 Finalized\n' + CALL + '"Finalized"\n'


class WalletTests(unittest.TestCase):
    def test_split_read(self):
        rows, _ = wallet_rows(RACE, WRITER, STORE)
        result = check_rows(rows)
        self.assertEqual(result.returncode, 12, result.stdout)
        self.assertIn("Invariant ObservedWL2 is violated", result.stdout)

    def test_both_coherent_answers(self):
        before = START + f'Tx {X} {A} - 1 1 NotYetFinalized\n' + CALL + '"NotYetFinalized"\n'
        after = START + f'Tx {X} {B} unread - - None\n' + CALL + 'null\n'
        for data in (before, after):
            rows, _ = wallet_rows(data, WRITER, STORE)
            result = check_rows(rows)
            self.assertEqual(result.returncode, 0, result.stdout)

    def test_bad_evidence(self):
        for raw in (RACE[:-1], START, RACE.replace(CALL, CALL.replace(X, Y)),
                    RACE.replace("1:" + B, "2:" + B), RACE.replace("Tx ", "Unknown ", 1),
                    RACE.replace(f"{G} {X}", f"{G} {X},{X}"), RACE.replace("Finalized", "False"),
                    RACE.replace(f"Commit {B} {G}", f"Commit {B} {A}")):
            with self.subTest(raw=raw), self.assertRaises(ValueError):
                wallet_rows(raw, WRITER, STORE)

    def test_unrelated_storage(self):
        with self.assertRaisesRegex(ValueError, "Notify"):
            wallet_rows(RACE, WRITER, STORE.replace("Notify 1:" + B, "Notify 1:" + A))

    def test_tip_byte_order(self):
        values = list(range(32))
        tip = rpc(f'Rpc getbestblockheightandhash [] {{"height":1,"hash":{values}}}', None)
        self.assertEqual(tip["hash"], bytes(values[::-1]).hex())
        with self.assertRaises(ValueError):
            rpc('Rpc getbestblockheightandhash [] {"height":true,"hash":[1]}', None)
