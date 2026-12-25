"""Isolated bounded check of the proposed ZIP alternative, separate from TL-L001."""
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from checks import expect, tlc


def check():
    with TemporaryDirectory() as tmp:
        cfg = Path(tmp) / "Repair.cfg"
        def run(fault, window=12, invariant="ByWindow", violation=True,
                route="Guided", need="Decision"):
            cfg.write_text(f'CONSTANT Fault = "{fault}"\nCONSTANT Losses = 1\n'
                           f'CONSTANT CheckRoute = "{route}"\nCONSTANT CheckNeed = "{need}"\n'
                           f'CONSTANT Window = {window}\nSPECIFICATION Spec\nINVARIANT {invariant}\n')
            result = tlc(HERE / "RepairWindow.tla", cfg, HERE.parent / "spec/Repair.tla")
            scope = f"{route} {need}" if invariant == "NoWitness" else "all routes"
            expect(result, f"repair {scope} {fault} {window} {invariant}",
                   violation=invariant if violation else None)
        run("None", violation=False)
        run("None", window=11)
        for route in ("Periodic", "Guided"):
            for need in ("Proposal", "Decision"):
                run("None", invariant="NoWitness", route=route, need=need)
        run("None", invariant="NoWitness", need="NoGap")
        for fault in ("Request", "Evaluate", "Offer", "Admit", "Verify", "Process",
                      "Stale", "Expired", "Header", "Mixed"):
            run(fault)


if __name__ == "__main__":
    check()
