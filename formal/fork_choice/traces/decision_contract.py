"""Match the actual decision boundaries to the binary test instructions."""

from pathlib import Path
import re
import sys

from contract import check_admissions
from replay import decision_capture


def decision_contract(trace, log, scene):
    fork, decisions = decision_capture(trace)
    output, rows, commits = check_admissions(fork, log)
    # Row 1 is genesis. The harness sometimes submits the same setup block
    # twice. The writer admits it only once, as in check_admissions.
    parents = {rows[0][3]: None}
    expected = []
    for line in output.splitlines():
        load = re.fullmatch(r" +P +LOAD_POW \(\d+ - ([0-9a-f]{64}), parent: ([0-9a-f]{64})\)", line)
        if load:
            child, parent = load.groups()
            if parent not in parents:
                raise ValueError("unknown parent in harness")
            parents.setdefault(child, parent)
        pos = re.fullmatch(r" +P +LOAD_POS \(([0-9a-f]{64}), snapshot: ([0-9a-f]{64}), hdrs: .+\)", line)
        if pos:
            if pos[2] not in parents:
                raise ValueError("snapshot not yet admitted")
            expected.append((len(parents) + len(expected) + 1, pos[1], pos[2]))

    actual = [(r["sequence"], r["tfc"], r["snapshot"]) for r in decisions]
    if actual != expected:
        raise ValueError("decision order, TFC or snapshot differs from harness")

    def on_chain(block, tip):
        while tip is not None:
            if block == tip:
                return True
            if tip not in parents:
                raise ValueError("unknown PoW tip")
            tip = parents[tip]
        return False

    last = decisions[-1]
    if scene == "fork":
        if len(decisions) != 4 or on_chain(last["snapshot"], last["bestBefore"]):
            raise ValueError("expected fourth decision on the losing branch")
        # A later PoW admission must still be able to select that branch.
        if rows[-1][6] != commits[-1][1] or rows[-1][-1] != last["snapshot"]:
            raise ValueError("missing subsequent winning admission citing the decision")
    elif scene == "extension":
        if len(decisions) != 3 or not any(
            r["finBefore"] != "-" and r["finBefore"] != r["snapshot"]
            and on_chain(r["snapshot"], r["bestBefore"]) for r in decisions
        ):
            raise ValueError("expected a decision above an existing local marker")
    else:
        raise ValueError("unknown scenario")
    print(f"Matched {len(decisions)} decisions and {len(commits)} admissions in order ({scene}).")


if __name__ == "__main__":
    decision_contract(Path(sys.argv[1]).read_text(), Path(sys.argv[2]).read_text(), sys.argv[3])
