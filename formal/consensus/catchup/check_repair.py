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
        run("None", invariant="NoGapDoesNotDeliver", violation=False)
        for route in ("Periodic", "Guided"):
            for need in ("Proposal", "Decision"):
                run("None", invariant="NoWitness", route=route, need=need)
        run("None", invariant="NoWitness", need="NoGap")
        for fault in ("Request", "Evaluate", "Offer", "Admit", "Verify", "Process",
                      "Stale", "Expired", "Header", "Mixed", "Acknowledgement",
                      "Partial", "Unverified", "Unprocessed"):
            run(fault)

        # Service opportunities and wall time are distinct. Twelve opportunities
        # imply a deadline only with a bound on every intervening service gap.
        def clock(fault="None", max_gap=2, deadline=24, violation=False):
            cfg.write_text(f'CONSTANT Fault = "{fault}"\nCONSTANT Losses = 1\n'
                           'CONSTANT CheckRoute = "Guided"\nCONSTANT CheckNeed = "Decision"\n'
                           f'CONSTANT Window = 12\nCONSTANT MaxGap = {max_gap}\n'
                           f'CONSTANT Deadline = {deadline}\nSPECIFICATION ClockSpec\n'
                           'INVARIANT ByDeadline\n')
            result = tlc(HERE / "RepairClock.tla", cfg,
                         HERE / "RepairWindow.tla", HERE.parent / "spec/Repair.tla")
            expect(result, f"repair wall deadline gap={max_gap} deadline={deadline} {fault}",
                   violation="ByDeadline" if violation else None)
        clock()
        clock(deadline=23, violation=True)
        clock("UnboundedDelay", violation=True)


def check_draft():
    """Finite draft 1-5 safety and reachable witnesses; no activation policy."""
    with TemporaryDirectory() as tmp:
        cfg = Path(tmp) / "Draft.cfg"
        def run(fault, invariant, violation=False):
            cfg.write_text(f'CONSTANT Fault = "{fault}"\nSPECIFICATION Spec\n'
                           f'INVARIANT {invariant}\n')
            result = tlc(HERE / "RepairDraft.tla", cfg)
            expect(result, f"repair draft {fault} {invariant}",
                   violation=invariant if violation else None)
        for invariant in ("GapFree", "RetryCap", "Rotating", "HintDoesNotSuppress", "BoundedState"):
            run("None", invariant)
        for fault, invariant in (("Gap", "GapFree"), ("Uncapped", "RetryCap"),
                                 ("SameSource", "Rotating"), ("Suppress", "HintDoesNotSuppress")):
            run(fault, invariant, True)
        for invariant in ("NoLateWitness", "NoHintRetryWitness", "NoHistoricalWitness", "NoRejectWitness"):
            run("None", invariant, True)
        run("RejectLate", "NoLateWitness")


def check_parts():
    """Draft 7/8: bounded verified parts and conditional finite stage service."""
    with TemporaryDirectory() as tmp:
        cfg = Path(tmp) / "Parts.cfg"
        def run(fault, predicate, violation=False, temporal=False):
            kind = "PROPERTY" if temporal else "INVARIANT"
            cfg.write_text(f'CONSTANT Fault = "{fault}"\nSPECIFICATION PartsSpec\n'
                           f'{kind} {predicate}\n')
            result = tlc(HERE / "RepairParts.tla", cfg)
            label = f"repair parts {fault} {predicate}"
            if temporal and violation:
                if result.returncode != 13 or "Temporal properties were violated" not in result.stdout:
                    raise SystemExit(f"{result.stdout}\nUnexpected TLC result for {label}")
                print(f"{label}: temporal fault detected", flush=True)
            else:
                expect(result, label, violation=predicate if violation else None)
        for invariant in ("RetainVerified", "PartsBound", "CompleteAuthority"):
            run("None", invariant)
        for fault, invariant in (("DropParts", "RetainVerified"),
                                 ("AckCredit", "CompleteAuthority"),
                                 ("PartialAuthority", "CompleteAuthority")):
            run(fault, invariant, True)
        for witness in ("NoStableWitness", "NoFetchWitness", "NoCompletePartsWitness", "NoAckWithoutCreditWitness"):
            run("None", witness, True)
        run("None", "ConditionalFiniteDelivery", temporal=True)
        for fault in ("NoFetch", "NoReceipt", "NoVerification", "NoProcessing"):
            run(fault, "ConditionalFiniteDelivery", True, temporal=True)
        run("None", "UnconditionalDelivery", True, temporal=True)


if __name__ == "__main__":
    check()
    check_draft()
    check_parts()
