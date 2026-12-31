"""Finite WL3/4 controls; Recency=1 is only a model bound, never policy."""

from pathlib import Path
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from checks import expect, tlc


INVARIANTS = ("DisclosureSafe", "ObservationSafe", "ResetSafe", "BindingSafe",
              "NodeClaimSafe", "IndependentClaimSafe")
FAULTS = {"restore": "ResetSafe", "checkpoint": "ResetSafe",
          "delete": "ResetSafe", "restart": "ResetSafe",
          "stale": "DisclosureSafe", "certificate": "IndependentClaimSafe"}


def run(fault, invariant, recency=1):
    with TemporaryDirectory() as tmp:
        cfg = Path(tmp) / "Readiness.cfg"
        cfg.write_text(f'CONSTANT Recency = {recency}\nCONSTANT Fault = "{fault}"\n'
                       'INIT Init\nNEXT Next\n'
                       + "".join(f"INVARIANT {name}\n" for name in invariant),
                       encoding="ascii")
        return tlc(HERE / "WalletReadiness.tla", cfg,
                   HERE.parent / "spec" / "Wallet.tla",
                   HERE.parent / "spec" / "Finality.tla")


if __name__ == "__main__":
    for recency in (0, 1, 2):
        expect(run("none", INVARIANTS, recency), f"WL3/4 normal bound {recency}")
    for control, violated in (("stall", "AlwaysFresh"),
                              ("catch-up", "AlwaysCaughtUp")):
        expect(run("none", (violated,)), f"WL3/4 {control} reachability",
               violation=violated)
    for fault, violated in FAULTS.items():
        expect(run(fault, (violated,)), f"WL3/4 {fault} control", violation=violated)
