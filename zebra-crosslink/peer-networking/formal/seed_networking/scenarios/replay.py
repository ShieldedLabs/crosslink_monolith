"""Check the corpus count and independently replay the named virtual runs with TLC."""

import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "traces"))
from check_trace import check


def replay(out):
    cases = json.loads((out / "cases.json").read_text())["cases"]
    directory = out / "simulation"
    if int((directory / "count").read_text()) != len(cases):
        raise ValueError("partial Rust replay")
    for name, case in cases.items():
        if name.startswith("graph_"):
            continue
        result = check((directory / f"{name}.trace").read_text())
        (directory / f"{name}.log").write_text(result.stdout)
        if case["late"]:
            ok = result.returncode == 12 and "Invariant HandoffDeadline is violated" in result.stdout
        else:
            ok = result.returncode == 0 and "No error has been found" in result.stdout
        if not ok:
            raise ValueError(f"unexpected TLC result in {name}.log")
        print(name, "expected deadline violation" if case["late"] else "within handoff budget")


if __name__ == "__main__":
    replay(Path(sys.argv[1]))
