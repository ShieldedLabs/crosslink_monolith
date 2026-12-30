"""Bounded P-083 rotation lemma; run the Rust Config::proposer test separately."""

from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from checks import expect, tlc

SPEC = HERE.parent / "spec"
expect(tlc(HERE / "Rotation.tla", HERE / "Rotation.cfg",
           SPEC / "Choices.tla", SPEC / "Voting.tla"),
       "P-083 fixed-roster rotation", states=(1 + 2 + 6 + 24 + 120 + 720) * 17)
