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


if __name__ == "__main__":
    main()
