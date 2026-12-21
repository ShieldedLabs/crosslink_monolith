"""Public browser files. Static HTML, JS and CSS with small on-demand term files."""
from __future__ import annotations

from collections import defaultdict
import hashlib
import json
from pathlib import Path
import shutil

from manual import book
from register import examples
from register.__main__ import check, compare_committed_history, serialized
from register.build import load_inventory, make
from register.capture import REGISTER, receipt
from register.core import Index
from .validate import validate
from . import brief, checksums, comparisons, engine, offline, separation, worksheets

HERE = Path(__file__).resolve().parent
MAX_CHUNK = 230_000


def pack(obj) -> str:
    return json.dumps(obj, sort_keys=True, ensure_ascii=False, separators=(",", ":"), allow_nan=False)


def term(row: dict, used: list[str]) -> str:
    """Keep canonical kernel data as text, preserving integers wider than JS Numbers."""
    display = {k: v for k, v in row.items() if k != "kernel"}
    display["kernelJson"] = json.dumps(row["kernel"], ensure_ascii=False,
                                       separators=(",", ":"), allow_nan=False)
    display["usedBy"] = sorted(set(used))
    return pack(display)


def write_terms(out: Path, index: Index, classification: dict, size: int = MAX_CHUNK,
                *, boundaries: dict | None = None, decisions: list | None = None,
                pairs: list | None = None) -> None:
    if classification.keys() != index.keys():
        raise ValueError("Every declaration needs a review classification")
    used = defaultdict(list)
    for name, row in index.items():
        for field in ("typeDeps", "valueDeps", "proofDeps"):
            for target in row[field]:
                if target in index and target != name:
                    used[target].append(name)
    names, rows, chunks = [], [], []
    length = 2
    folder = out / "terms"
    folder.mkdir()

    def flush() -> None:
        encoded = ("[" + ",".join(rows) + "]").encode("utf-8")
        key = hashlib.sha256(encoded).hexdigest()
        chunks.append(key)
        (folder / (key + ".json")).write_bytes(encoded)

    for name in sorted(index, key=lambda n: (index[n]["module"], n)):
        row = index[name]
        line = term(row, used[name])
        size_of_row = len(line.encode("utf-8")) + 1
        if rows and length + size_of_row > size:
            flush()
            rows = []
            length = 2
        names.append([name, row["module"], row["kind"], classification[name],
                      len(chunks), len(rows), row["line"], row["private"]])
        rows.append(line)
        length += size_of_row
    if rows:
        flush()
    # Encode local edges by row number. Requesting a review path never
    # requires the full multi-megabyte declaration export in the browser.
    positions = {entry[0]: i for i, entry in enumerate(names)}
    edges = [[[positions[key] for key in sorted(set(index[entry[0]][field]))
               if key in positions and key != entry[0]]
              for field in ("typeDeps", "valueDeps", "proofDeps")] for entry in names]
    (out / "names.json").write_text(pack({"names": names, "chunks": chunks, "edges": edges,
                                          "separation": boundaries, "decisions": decisions, "pairs": pairs}))


def seal_page(out: Path, revision: str = "") -> None:
    """Tie both payloads to this rendered page, including across releases."""
    path = out / "index.html"
    meta = [f'<meta name="review-revision" content="{revision}">']
    for name in ("register", "names"):
        digest = hashlib.sha256((out / (name + ".json")).read_bytes()).hexdigest()
        meta.append(f'<meta name="{name}-sha256" content="{digest}">')
    path.write_text(path.read_text().replace("</head>", "  " + "\n  ".join(meta) + "\n</head>"))


def render(report: dict, index: Index, classification: dict, api: str, out: Path) -> None:
    if not report["checked"]["full"] or report["checked"]["fresh"] != "Replay":
        raise ValueError("Publication requires a full signed-fixture run and joint kernel replay")
    out.mkdir(parents=True, exist_ok=False)
    for file in ["index.html", "review.css", "review.js", "graph.js", "mark.svg"]:
        shutil.copyfile(HERE / file, out / file)
    (out / "register.json").write_text(serialized(report))
    (out / "surface.tsv").write_text(api)
    records = (REGISTER / examples.FILE).read_bytes()
    examples.confirm(records, report["checked"]["examplesDigest"])
    (out / examples.FILE).write_bytes(records)
    (out / comparisons.TRIALS).write_bytes(comparisons.trial_table(report, records))
    shutil.copyfile(engine.TABLE, out / engine.FILE)
    revision = worksheets.review_pin()
    digest = worksheets.produce(out, report, index, revision)
    book.produce(report, index, out / "manual", revision, digest)
    decisions = brief.decisions(report)
    pairs = comparisons.describe(report, records)
    offline.path(out, revision).write_bytes(offline.contents(out, report, decisions, revision, pairs))
    write_terms(out, index, classification, boundaries=separation.review(index), decisions=decisions, pairs=pairs)
    from .progress import attach
    seal_page(out, revision)
    attach(out)
    (out / checksums.FILE).write_bytes(checksums.catalogue(out))


def snapshot(work: Path) -> tuple[dict, Index, dict, str]:
    """Check the published questions against the given full replay."""
    lock = json.loads((REGISTER / "register.json").read_text())
    index = load_inventory(work / "inventory.json")
    verified = receipt(work, index, lock["source"])
    report, mapping, api = make(index, verified)
    compare_committed_history(report)
    check(report, api, REGISTER)
    return report, index, mapping, api


def build(work: Path, out: Path) -> dict:
    if out.exists():
        raise ValueError("Use a fresh output directory")
    report, index, mapping, api = snapshot(work)
    render(report, index, mapping, api, out)
    validate(out, report, index, mapping, api)
    return report
