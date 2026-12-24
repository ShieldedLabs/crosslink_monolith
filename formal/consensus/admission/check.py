"""P-091: fair processing needs an admission opportunity under sustained pressure."""
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from checks import expect, tlc


def main():
    module = HERE / "Admission.tla"
    expect(tlc(module, HERE / "Reserved.cfg"), "reserved admission premise")
    result = tlc(module, HERE / "Unreserved.cfg")
    if (result.returncode != 13 or "Temporal properties were violated" not in result.stdout
            or "Back to state" not in result.stdout):
        raise SystemExit(f"{result.stdout}\nMissing unreserved-admission counterexample")
    print("unreserved admission: infinite starvation counterexample detected")

    service = HERE / "Service.tla"
    expect(tlc(service, HERE / "Service.cfg"), "admitted nonbulk service")
    expect(tlc(service, HERE / "ServiceBulk.cfg"), "admitted bulk service")
    expect(tlc(service, HERE / "ServiceSeven.cfg"),
           "seven completed receives are insufficient", violation="ServedBySeven")
    expect(tlc(service, HERE / "ServiceIdle.cfg"),
           "missed service opportunity", violation="OpportunityWithinBound")

    capacity = HERE / "SeedCapacity.tla"
    for name, violation in (("Reserved", None), ("BorrowRecall", None),
                            ("BorrowNoRecall", "SeedWithinBound"),
                            ("Unreserved", "SeedWithinBound")):
        expect(tlc(capacity, HERE / f"Seed{name}.cfg"),
               f"seed capacity {name}", violation=violation)

    pressure = HERE / "SeedPressure.tla"
    for name, violation in (("Reserved", None), ("BorrowRecall", None),
                            ("BorrowNoRecall", "SeedWithinSix"),
                            ("Unreserved", "SeedWithinSix"),
                            ("RecallFive", "SeedWithinFive"),
                            ("Oversize", "SeedWithinSix")):
        expect(tlc(pressure, HERE / f"Pressure{name}.cfg"),
               f"variable-size pressure {name}", violation=violation)

    rotation = HERE / "SeedRotation.tla"
    for name, violation in (("Available", None),
                            ("Interrupted", "BothStartedByTwo"),
                            ("Isolated", None),
                            ("ResetOthers", "OtherSessionRetained")):
        expect(tlc(rotation, HERE / f"Rotation{name}.cfg"),
               f"seed key rotation {name}", violation=violation)


if __name__ == "__main__":
    main()
