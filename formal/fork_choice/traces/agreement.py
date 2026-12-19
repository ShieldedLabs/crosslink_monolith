"""C2 compares matched updates. C3 compares whole histories without a shared clock."""

from pathlib import Path
import re
import sys

from ancestry import events
from participation import HASH, history


def agreement_rows(left, right):
    traces = [history(left), history(right)]
    genesis, sigma = traces[0][0]["best"][0], traces[0][0]["sigma"]
    paths = {genesis: [genesis], "-": []}
    views = []
    for node, rows in enumerate(traces):
        if rows[0]["best"] != [genesis] or rows[0]["sigma"] != sigma:
            raise ValueError("different genesis or confirmation depth")
        if not any(r["fin"] != "-" for r in rows):
            raise ValueError("both nodes must have a defined marker during the capture")
        for r in rows:
            if r["commit"]:
                child, parent = r["args"][:2]
                path = paths[parent] + [child]
                if paths.setdefault(child, path) != path:
                    raise ValueError("same PoW hash with different ancestry")
            views.append(dict(node=node, sequence=r["sequence"], best=r["best"],
                              finalized=paths[r["fin"]], sigma=sigma))
    return views


def holdings_rows(left, right):
    """The last commit in each capture is the update under comparison."""
    pair = []
    for trace in (left, right):
        r = history(trace)[-1]
        if (not r["commit"] or r["oldTip"] == r["best"][-1] or r["before"] == "-"
                or r["snapshot"] == "-" or not r["held"]):
            raise ValueError("expected a tip change with initialized fin and a held decision")
        pair.append({k: r[k] for k in ("sequence", "oldTip", "best", "before", "cited",
                                      "stopped", "sigma", "snapshot", "fin")})
    return pair


def witness(trace, ancestry, log, rule):
    """Match one side of the supplied sibling decisions against both probes and test output."""
    rows = history(trace)
    log = re.sub(r"\x1b\[[0-9;]*m", "", log)
    edges = re.findall(rf"^ +P +LOAD_POW \(\d+ - ({HASH}), parent: ({HASH})\)$", log, re.M)
    loads = re.findall(rf"^ +P +LOAD_POS \(({HASH}), snapshot: ({HASH}),", log, re.M)
    markers = re.findall(rf"^ +P +EXPECT_FINALIZED_TIP \(({HASH})\)$", log, re.M)
    tips = re.findall(rf"^ +P +EXPECT_POW_TIP \(({HASH})\)$", log, re.M)
    commits = [r for r in rows if r["commit"]]
    decided = [r for r in rows if r["decided"]]
    publications = [(kind, c, p, args[0]) for _, kind, c, p, args, _ in events(ancestry)
                    if kind in ("Commit", "Decide")]
    published = [(c, p, snapshot) for kind, c, p, snapshot in publications if kind == "Decide"]
    if (len(loads) != (3 if rule == "C2" else 2) or len(markers) != 3 or not edges
            or edges != [tuple(r["args"][:2]) for r in commits]
            or any(r["best"][-1] != r["args"][0] for r in commits)
            or tips != [rows[-1]["best"][-1]]
            or any(r["stopped"] for r in rows)):
        raise ValueError("unexpected admissions, decisions or stopped node")
    root, initial = loads[0]
    child, snapshot = loads[-1]
    last = rows[-1]
    if (last["sigma"] != 3 or any(r["boot"] for r in rows[1:])
            or published != [(c, loads[i-1][0] if i else "-", snap)
                             for i, (c, snap) in enumerate(loads)]
            or [r["snapshot"] for r in decided] != [snap for _, snap in loads]
            or markers != [initial, initial, last["fin"]]
            or decided[-1]["before"] != initial or decided[-1]["fin"] != initial
            or last["fin"] == initial):
        raise ValueError("missing decision, initial marker or marker advance")
    if rule == "C2":
        parent, cited = loads[1]
        if (publications[-2:] != [("Decide", child, parent, snapshot),
                                 ("Commit", *edges[-1], parent)]
                or last["cited"] != cited or last["fin"] != cited or cited == snapshot):
            raise ValueError("expected the tip to cite the parent of the newest TFC")
        return root, parent, child, snapshot
    if last["cited"] != snapshot or last["best"][-2] != snapshot:
        raise ValueError("missing shallow citation")
    return root, child, snapshot, rows[-1]


def contract(left, right, rule):
    a, b = (witness(*capture, rule) for capture in (left, right))
    if rule == "C2":
        if a[:2] != b[:2] or a[2] == b[2] or a[3] == b[3]:
            raise ValueError("expected distinct children of the same cited TFC")
        print("Matched a common citation and sibling decisions with different snapshots.")
        return
    if (a[0] != b[0] or a[1] == b[1] or a[2] in b[3]["best"] or b[2] in a[3]["best"]
            or a[3]["fin"] == b[3]["fin"]):
        raise ValueError("expected sibling TFCs, competing snapshots and distinct markers")
    print("Matched sibling TFCs on competing PoW branches and two different local markers.")


if __name__ == "__main__":
    files = [Path(p).read_text() for p in sys.argv[2:]]
    contract(files[:3], files[3:], sys.argv[1])
