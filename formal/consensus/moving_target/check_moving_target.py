"""P-090 conditional moving-tip throughput lemma and insufficient-service controls."""

from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from checks import expect, tlc

MODULE = HERE / "MovingTarget.tla"
expect(tlc(MODULE, HERE / "MovingTarget.cfg"), "P-090 moving-tip capacity", states=None)
expect(tlc(MODULE, HERE / "MovingTargetEqual.cfg"),
       "P-090 equal-rate negative control", violation="Drained")
expect(tlc(MODULE, HERE / "MovingTargetSlow.cfg"),
       "P-090 insufficient-rate negative control", violation="BoundedGap")
