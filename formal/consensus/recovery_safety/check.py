"""Bounded image admission and recovery safety with independent fault controls."""
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from checks import expect, tlc

INVARIANTS = ("AdmissionSafe", "SigningSafe", "StopSafe", "MarkerSafe")
FAULTS = {"stale": "AdmissionSafe", "missing": "AdmissionSafe",
          "scope": "AdmissionSafe", "slots": "AdmissionSafe",
          "loss": "SigningSafe", "stop": "SigningSafe",
          "stop-record": "StopSafe", "marker": "MarkerSafe"}


def run(fault, invariants):
    with TemporaryDirectory() as tmp:
        config = Path(tmp) / "Recovery.cfg"
        config.write_text(f'CONSTANT Fault = "{fault}"\nINIT Init\nNEXT Next\n'
                          + "".join(f"INVARIANT {i}\n" for i in invariants),
                          encoding="ascii")
        return tlc(HERE / "RecoverySafety.tla", config)


if __name__ == "__main__":
    expect(run("none", INVARIANTS), "bounded recovery normal")
    for reached in ("NeverAdmitted", "NeverSigned", "NeverStopped", "NeverReported"):
        expect(run("none", (reached,)), f"normal {reached} reachability",
               violation=reached)
    for fault, violated in FAULTS.items():
        expect(run(fault, (violated,)), f"{fault} control", violation=violated)
