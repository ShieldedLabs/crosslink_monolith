"""P-091: fair processing needs an admission opportunity under sustained pressure."""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from checks import expect, tlc


def check_models():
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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--models-only", action="store_true",
                        help="skip the separate Rust projection when run by the standalone runner")
    args = parser.parse_args()
    # checks.tlc already gives each TLC run its own working directory. Keep
    # Java's separate system temp path isolated too, without changing other
    # subprocesses or writing fingerprint/cache files into this checkout.
    with tempfile.TemporaryDirectory(prefix="admission-java-") as base:
        java_tmp = Path(base) / "java"
        java_tmp.mkdir()
        options = f"{os.environ.get('JAVA_TOOL_OPTIONS', '')} -Djava.io.tmpdir={java_tmp}".strip()
        with patch.dict(os.environ, {"JAVA_TOOL_OPTIONS": options}):
            check_models()

    if args.models_only:
        return
    projected = subprocess.run(
        [sys.executable, "-B", str(HERE / "selection_projection.py")],
        cwd=HERE, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        timeout=90,
    )
    if projected.returncode:
        raise SystemExit(f"guarded receive-selection projection failed:\n{projected.stdout}")
    print(projected.stdout, end="")


if __name__ == "__main__":
    main()
