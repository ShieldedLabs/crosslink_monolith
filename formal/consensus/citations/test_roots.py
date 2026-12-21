"""Checks for the local, uncommitted root profile. No proof circuit is assumed."""

import hashlib
import unittest

from merkle import Tree
from roots import Roots, split_pointer


def reference(chain, leaves):
    """Rebuild from scratch by splitting at the largest smaller power of two."""
    def digest(data):
        return hashlib.blake2b(data, digest_size=32, person=b"CLtrial" + chain.encode()).digest()

    def subtree(items):
        if not items:
            return b""
        if len(items) == 1:
            return digest(b"\x00" + items[0])
        middle = 1 << ((len(items) - 1).bit_length() - 1)
        return digest(b"\x01" + subtree(items[:middle]) + subtree(items[middle:]))

    return digest(b"\x02" + len(leaves).to_bytes(8, "little") + subtree(leaves)).hex()


class PointerRoots(unittest.TestCase):
    def test_incremental_matches_full_rebuild(self):
        for chain in ("PoW", "BFT"):
            tree = Tree(chain)
            leaves = []
            for n in range(130):
                self.assertEqual(tree.count, n)
                self.assertEqual(tree.root(), reference(chain, leaves))
                self.assertEqual(len(tree.peaks), n.bit_count())
                leaf = n.to_bytes(32, "little")
                leaves.append(leaf)
                tree = tree.append(leaf)
        self.assertNotEqual(reference("PoW", []), reference("BFT", []))
        self.assertNotEqual(reference("PoW", leaves), reference("BFT", leaves))
        self.assertNotEqual(reference("PoW", leaves), reference("PoW", leaves[::-1]))

    def test_branch_replacement_and_parent_certificates(self):
        chain = Roots()
        chain.boot("G", 0, "-")
        g, first, second = ("a" * 64, "b" * 64, "c" * 64)
        a, b = [f"{first}:1:0:" + key * 64 for key in "12"]
        chain.decide(0, g, "G", "-")
        chain.decide(1, first, "G", f"{g}:0:0:" + "0" * 64)
        chain.commit(1, "A", "G", a, "A")
        before = chain.report()
        chain.commit(1, "B", "G", b, "A")
        self.assertEqual(chain.report(), before)
        chain.commit(2, "B2", "B", b, "B2")
        self.assertEqual(chain.best.tree.count, 1)
        self.assertNotEqual(chain.report()["PoW"]["root"], before["PoW"]["root"])
        chain.decide(2, second, "B", a)
        self.assertEqual(chain.bft.tree.root(), reference("BFT", [split_pointer(a)[2]]))
        self.assertEqual(chain.best.tree.root(), reference("PoW", [split_pointer(b)[2]]))
        with self.assertRaises(ValueError):
            chain.commit(3, "B3", "B2", a, "B3")
        with self.assertRaises(ValueError):
            chain.commit(1, "B", "G", a, "B")
        with self.assertRaises(ValueError):
            chain.boot("B2", 2, a)

    def test_unavailable_is_never_a_null_pointer(self):
        self.assertEqual(split_pointer("-"), ("-", None, None))
        for token in ("?", "", "a" * 64, "a" * 64 + ":1:2:", "a" * 64 + ":0:-1:" + "0" * 64):
            with self.subTest(token=token), self.assertRaises(ValueError):
                split_pointer(token)


if __name__ == "__main__":
    unittest.main()
