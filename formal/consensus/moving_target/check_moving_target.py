"""P-090 conditional moving-tip throughput lemma and insufficient-service controls."""

from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from checks import expect, tlc

MODULE = HERE / "MovingTarget.tla"
expect(tlc(MODULE, HERE / "MovingTarget.cfg"), "P-090 available moving-tip capacity", states=70)
expect(tlc(MODULE, HERE / "MovingTargetRestored.cfg"),
       "P-090 bounded outage with enough remaining service", states=42)
expect(tlc(MODULE, HERE / "MovingTargetUnavailable.cfg"),
       "P-090 capacity without body availability control", violation="BoundedGap")
expect(tlc(MODULE, HERE / "MovingTargetLateRestore.cfg"),
       "P-090 recovery too late for finite horizon control", violation="Drained")
expect(tlc(MODULE, HERE / "MovingTargetEqual.cfg"),
       "P-090 equal-rate negative control", violation="Drained")
expect(tlc(MODULE, HERE / "MovingTargetSlow.cfg"),
       "P-090 insufficient-rate negative control", violation="BoundedGap")
