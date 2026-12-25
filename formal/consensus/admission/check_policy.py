"""Small desired-policy checks; transport behavior is outside these models."""
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from checks import expect, tlc


def check_policy():
    for name, violation in (("Claim", None), ("Three", None), ("Early", "Earlier"),
                            ("Clock", "Admitted"), ("First", "Admitted"),
                            ("Unavailable", "Admitted")):
        expect(tlc(HERE / "AdmissionWindows.tla", HERE / f"AdmissionWindows{name}.cfg"),
               f"recurring admission {name}", violation=violation)

    for name, violation in (("Bound", None), ("Bulk", None),
                            ("NoAdmission", "AdmissionWithinBound"),
                            ("Stall", "CompletedWithinBound"),
                            ("Selection", "SelectionIsCompletion"),
                            ("Early", "CompletedOneTickEarlier")):
        expect(tlc(HERE / "ServicePipeline.tla", HERE / f"ServicePipeline{name}.cfg"),
               f"service pipeline {name}", violation=violation)

    for name in ("Fair", "NoRetry", "Unreachable"):
        result = tlc(HERE / "SeedLifecycle.tla", HERE / f"SeedLifecycle{name}.cfg")
        if name == "Fair":
            expect(result, "conditional seed reconnect")
        elif result.returncode != 13 or "Temporal properties were violated" not in result.stdout:
            raise SystemExit(f"{result.stdout}\nMissing {name} reconnect control")
        else:
            print(f"seed reconnect {name}: temporal counterexample detected")
    for name, violation in (("Fair", None), ("NoRecall", "SeedBySix"),
                            ("NoFloor", "ClassFloors")):
        expect(tlc(HERE / "SeedRecallService.tla", HERE / f"SeedRecallService{name}.cfg"),
               f"seed class-floor recall {name}", violation=violation)


if __name__ == "__main__":
    check_policy()
