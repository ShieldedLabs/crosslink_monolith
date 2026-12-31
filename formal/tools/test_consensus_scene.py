"""Check the isolated Zebra capture environment without launching a node."""

import os
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import patch

with patch.object(sys, "path", [str(Path(__file__).resolve().parents[1] / "consensus"), *sys.path]):
    import checks


class SceneTests(unittest.TestCase):
    def test_stack_default_is_local_to_bft_capture(self):
        def run(command, *, env, **kwargs):
            self.assertNotIn("STALE_TRACE", env)
            self.assertEqual(env.get("RUST_MIN_STACK"), expected)
            Path(env[channel]).write_text("test observation\n", encoding="utf-8")
            return subprocess.CompletedProcess(command, 0, "")

        for channel, inherited, expected in (
            ("CHOICE_TRACE", None, "16777216"),
            ("ROUND_TRACE", None, "16777216"),
            ("CHOICE_TRACE", "33554432", "33554432"),
            ("OTHER_TRACE", None, None),
        ):
            with self.subTest(channel=channel, inherited=inherited), patch.dict(os.environ, clear=True):
                os.environ["STALE_TRACE"] = "unrelated"
                if inherited:
                    os.environ["RUST_MIN_STACK"] = inherited
                with patch.object(checks.subprocess, "run", side_effect=run):
                    self.assertEqual(checks.scene("fixture", channel), {channel: "test observation\n"})
                self.assertEqual(os.environ.get("RUST_MIN_STACK"), inherited)
                self.assertNotIn(channel, os.environ)
