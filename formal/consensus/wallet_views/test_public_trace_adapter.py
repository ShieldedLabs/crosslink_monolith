"""Invented 64-hex identities only; no node, files or stored wallet traces."""

import unittest

from public_trace_adapter import adapt_capture

G, A, B, X, Y = (s * 64 for s in "012ab")
FLAGS = "- false false - false false false -"
WRITER = (f"BftFinality 2 99 3\nBoot | {G} - {FLAGS}\n"
          f"Commit {A} {G} - - | {A} - {FLAGS}\n"
          f"Commit {B} {G} - - | {B} {B} {FLAGS}\n")
STORAGE = f"1 Load -\n2 Synced 1:{B}\n3 Cache 1:{B}\n4 Notify 1:{B}\n"
PREFIX = (f"Wallet 1\nCommit {A} {G} {X}\nBeginTx [\"{X}\"]\n"
          f"Commit {B} {G} {Y}\n")
TX_READ = f"Tx {X} {A} - 1 1 NotYetFinalized\n"
TX_RPC = f'Rpc get_tfl_tx_finality_from_hash ["{X}"] "NotYetFinalized"\n'
BLOCK = (f"Block {B} 1:{B} 1:{B} 1 Finalized\n"
         f'Rpc get_tfl_block_finality_from_hash ["{B}"] "Finalized"\n')
TIP = f'Rpc getbestblockhash [] "{B}"\n'


class AdapterTests(unittest.TestCase):
    def test_existing_capture_has_only_partial_status_fields(self):
        result = adapt_capture(PREFIX + TX_READ + TX_RPC + BLOCK + TIP, WRITER, STORAGE)
        self.assertEqual(result["outcome"], "inconclusive")
        self.assertEqual(result["reason"], "no-complete-status-response")
        self.assertEqual(result["checker_rows"], [])
        tx, block, tip = result["calls"]
        self.assertEqual(tx["query"], {"kind": "tx", "id": X})
        self.assertEqual(tx["observed"]["rpc"], {"status": "Confirmed"})
        self.assertEqual(tx["observed"]["service"],
                         {"status": "Confirmed", "tip": A, "fin": "-",
                          "recorded_height_plus_one": 2, "depth": 1})
        self.assertEqual(tx["observed"]["writer"], {"committed_occurrence_ids": [A]})
        self.assertEqual(tx["missing"][:4],
                         ["reply.tip", "reply.fin", "reply.block", "reply.depth"])
        self.assertIsNone(tx["checker_row"])
        # A known query or a unique height is not a block ID returned by RPC.
        self.assertEqual(block["observed"]["rpc"], {"status": "Final"})
        self.assertNotIn("depth", block["observed"]["service"])
        self.assertIn("reply.block", block["missing"])
        self.assertEqual(tip["outcome"], "not-status-call")
        self.assertIsNone(tip["checker_row"])

    def test_unread_marker_is_not_absent_marker_or_depth_zero(self):
        negative = f"Tx {X} {B} unread - - None\n"
        rpc = f'Rpc get_tfl_tx_finality_from_hash ["{X}"] null\n'
        result = adapt_capture(PREFIX + negative + rpc, WRITER, STORAGE)
        self.assertEqual(result["outcome"], "inconclusive")
        row = result["calls"][0]
        self.assertEqual(row["observed"]["rpc"], {"status": "NoBlock"})
        self.assertEqual(row["observed"]["service"],
                         {"status": "NoBlock", "tip": B, "recorded_height_plus_one": 0})
        self.assertNotIn("fin", row["observed"]["service"])
        self.assertNotIn("depth", row["observed"]["service"])
        self.assertIn("service.fin", row["missing"])
        self.assertEqual(row["observed"]["writer"]["committed_occurrence_ids"], [A])

    def test_status_mismatch_is_explicit_but_still_not_a_complete_reply(self):
        wrong_rpc = TX_RPC.replace('"NotYetFinalized"', '"Finalized"')
        result = adapt_capture(PREFIX + TX_READ + wrong_rpc, WRITER, STORAGE)
        self.assertEqual(result["outcome"], "observed-disagreement")
        self.assertEqual(result["reason"], "rpc-service-status-mismatch")
        self.assertEqual(result["calls"][0]["outcome"], "observed-disagreement")
        self.assertEqual(result["checker_rows"], [])
        self.assertIn("reply.tip", result["calls"][0]["missing"])

    def test_incomplete_capture_never_becomes_a_checker_row(self):
        for wallet, writer, storage in ((PREFIX + TX_READ + TX_RPC, WRITER, STORAGE[:-1]),
                                        (PREFIX + TX_READ + TX_RPC, WRITER[:-1], STORAGE),
                                        ((PREFIX + TX_READ + TX_RPC)[:-1], WRITER, STORAGE)):
            with self.subTest(wallet=wallet[-18:]):
                result = adapt_capture(wallet, writer, storage)
                self.assertEqual(result["outcome"], "inconclusive")
                self.assertEqual(result["reason"], "capture-incomplete-or-incompatible")
                self.assertEqual(result["checker_rows"], [])
                self.assertIn("validated-wallet-writer-storage-capture", result["missing"])

    def test_missing_text_is_explicitly_inconclusive(self):
        result = adapt_capture(None, WRITER, STORAGE)
        self.assertEqual(result["outcome"], "inconclusive")
        self.assertEqual(result["reason"], "capture-not-text")
        self.assertEqual(result["checker_rows"], [])

    def test_separate_tip_rpc_cannot_complete_status_call(self):
        capture = f"Wallet 1\nCommit {A} {G} {X}\nCommit {B} {G} {Y}\n" + TIP
        result = adapt_capture(capture, WRITER, STORAGE)
        self.assertEqual(result["reason"], "no-status-call")
        self.assertEqual(result["checker_rows"], [])
        self.assertEqual(result["calls"][0]["kind"], "BestTip")


if __name__ == "__main__":
    unittest.main()
