"""Runner controls only; these do not substitute for a real-node capture."""
import tempfile
from pathlib import Path
from types import SimpleNamespace
import unittest

import run_regtest as runner


class VerifiedFixture(unittest.TestCase):
    def test_cache_fault_preservation_requires_warning_and_unchanged_bytes(self):
        warning = "Derived peer cache unavailable; preserving checkpoint and rebuilding peer hints in memory"
        for kind in ("corrupt", "unwritable"):
            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                config = '[state]\ncache_dir=' + repr(str(root / "state")) + '\n'
                path, sentinel = runner.install_cache_fault(config, root, kind, "observed-chain")
                self.assertTrue(path.is_relative_to(root / "state" / "observed-chain" / "public-peers"))
                runner.preserved_cache_fault(path, sentinel, warning)
                with self.assertRaises(runner.regtest.Failure):
                    runner.preserved_cache_fault(path, sentinel, "")
                path.write_bytes(b"overwritten")
                with self.assertRaises(runner.regtest.Failure):
                    runner.preserved_cache_fault(path, sentinel, warning)
                with self.assertRaises(FileExistsError):
                    runner.install_cache_fault(config, root, kind, "observed-chain")
        with tempfile.TemporaryDirectory() as tmp, self.assertRaises(runner.regtest.Failure):
            runner.install_cache_fault('[state]\ncache_dir="/unowned"\n', Path(tmp), "corrupt", "observed-chain")

    def test_namespace_comes_from_unique_actual_controller_directory(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cache = root / "state"
            config = '[state]\ncache_dir=' + repr(str(cache)) + '\n'
            with self.assertRaises(runner.regtest.Failure):
                runner.cache_namespace(config, root)
            (cache / "runtime-version" / "public-peers" / "regtest").mkdir(parents=True)
            self.assertEqual(runner.cache_namespace(config, root), "runtime-version")
            (cache / "another-version" / "public-peers" / "regtest").mkdir(parents=True)
            with self.assertRaises(runner.regtest.Failure):
                runner.cache_namespace(config, root)
            with self.assertRaises(runner.regtest.Failure):
                runner.install_cache_fault(config, root, "corrupt", "../escape")

    def test_default_aggregate_requires_controller_and_useful_service(self):
        good = "event=network.public_peer_policy isolation=Diagnostics { useful_verified_links: 1 }"
        self.assertEqual(runner.aggregate_contribution(good), 1)
        for text in ["", good.replace(": 1", ": 0"), good.replace("useful_verified_links", "connections"), good + "\n" + good.replace(": 1", ": 0"), good + "\nPrivate peer snapshots enabled"]:
            with self.subTest(text=text), self.assertRaises(ValueError):
                runner.aggregate_contribution(text)

    def test_config_keeps_owned_paths_and_exact_public_classified_endpoints(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            args = SimpleNamespace(port_base=31980, start_unix=1, dilation=1, seed="fixture")
            nodes = [SimpleNamespace(index=i, peer=f"[::ffff:127.0.0.1]:{runner.regtest.ports(31980, i)['stp']}:{runner.regtest.TRANSPORT_MAGIC}:{runner.regtest.TRANSPORT_KEYS[i]}") for i in range(2)]
            template = (runner.regtest.HERE / "node0.toml.in").read_text()
            for i in range(2):
                config = runner.regtest.tomllib.loads(runner.verified_config(template, root, nodes[i], nodes[1-i], args))
                state = config["state"]
                self.assertEqual(state["network_bind_ip"], ("45.1.1.1", "45.2.1.1")[i])
                self.assertIn(("45.2.1.1", "45.1.1.1")[i], state["network_initial_peers"][0])
                self.assertTrue(state["network_connect_only"])
                self.assertTrue(state["network_public_peer_policy"]["local_peer_diagnostics"])
                self.assertEqual(config["network"]["initial_testnet_peers"], [])
                self.assertTrue(state["cache_dir"].startswith(str(root)))
                args.default_policy = True
                default = runner.regtest.tomllib.loads(runner.verified_config(template, root, nodes[i], nodes[1-i], args))
                self.assertNotIn("network_public_peer_policy", default["state"])
                args.default_policy = False

    def test_credit_rejects_empty_stale_zero_wrong_identity_and_duplicate(self):
        header = "unix_seconds=1\nidentity group outbound known_source selected trial commits request_timeouts last_committed_request_age_ms\n"
        good = "aa 1 true false false false 1 0 100\n"
        self.assertEqual(runner.contribution(header + good, "aa", now=1, expected_group=1)[6], "1")
        for rows in ["", good.replace(" 1 0 100", " 0 0 100"), good.replace("100", "20000"), good.replace("100", "-"), good.replace("aa", "bb"), good + good, good.replace(" 1 true", " - true")]:
            with self.subTest(rows=rows), self.assertRaises(ValueError):
                runner.contribution(header + rows, "aa", now=1, expected_group=1)
        for stamp, now in [("unix_seconds=1", 21), ("unix_seconds=2", 1), ("unix_seconds=-1", 1), ("unix_seconds=1x", 1), ("wrong=1", 1)]:
            with self.subTest(stamp=stamp, now=now), self.assertRaises(ValueError):
                runner.contribution((header + good).replace("unix_seconds=1", stamp), "aa", now=now, expected_group=1)
        with self.assertRaises(ValueError):
            runner.contribution(header + good, "aa", now=1, expected_group=2)
        with self.assertRaises(ValueError):
            runner.contribution(header + good.replace("100", "1000"), "aa", now=19, expected_group=1)


if __name__ == "__main__":
    unittest.main()
