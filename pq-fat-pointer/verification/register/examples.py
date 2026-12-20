"""Per-case records for deterministic public examples. No fixture contents or host paths."""
from __future__ import annotations

from collections import Counter
from hashlib import sha256
from pathlib import Path
import re

FILE = "examples.tsv"
HEADER = ("scope\tcase\tstatement_bytes\tinput_bytes\tstatement_sha256\tinput_sha256"
          "\texpected\tlean\trust\tdisclosed_trace\n")


def describe(scope: str, name: str, statement: bytes, data: bytes, expected: str) -> list[str]:
    return [scope, name, str(len(statement)), str(len(data)),
            sha256(statement).hexdigest(), sha256(data).hexdigest(), expected]


def record(path: Path | None, items: list[list[str]], results: dict[str, list[str]]) -> None:
    if path is None:
        return
    lines = [HEADER]
    for row, lean, rust in zip(items, results["Lean"], results["Rust"], strict=True):
        traced = lean.endswith(" traced")
        lines.append("\t".join([*row, lean.removesuffix(" traced"), rust,
                                 "yes" if traced else "no"]) + "\n")
    data = "".join(lines).encode()
    parse(data)
    with path.open("xb") as out:
        out.write(data)


def parse(data: bytes) -> list[list[str]]:
    text = data.decode("ascii")
    if not text.startswith(HEADER) or not text.endswith("\n") or "\r" in text:
        raise ValueError("Invalid example header or line ending")
    rows, seen = [], set()
    for line in text.removeprefix(HEADER).splitlines():
        row = line.split("\t")
        scope, label, st, size, a, b, want, lean, rust, trace = row
        if (scope not in ("admission", "vote") or not re.fullmatch(r"[A-Za-z][ -~]*", label)
                or (scope, label) in seen):
            raise ValueError("Invalid or repeated example identity")
        seen.add((scope, label))
        if not all(re.fullmatch(r"(0|[1-9][0-9]*)", field) for field in (st, size)) or not all(
                re.fullmatch("[0-9a-f]{64}", field) for field in (a, b)):
            raise ValueError("Invalid example size or digest")
        if (lean != want or rust != want or trace not in ("yes", "no")
                or (scope == "admission" and trace != "no")):
            raise ValueError("Inconsistent example results for " + label)
        if want != "reject":
            if st != "238":
                raise ValueError("Expected a complete public statement")
            if scope == "vote":
                if want != "accept":
                    raise ValueError("Expected an application decision")
            elif not re.fullmatch("[1-9][0-9]*", want) or not int(want) <= int(size) <= 2**20:
                raise ValueError("Expected a bounded prefix offset")
        rows.append(row)
    if not rows:
        raise ValueError("Empty example record")
    return rows


def collect(work: Path, full: bool) -> bytes:
    parts = []
    for scope in ("admission", "vote"):
        data = (work / f"{scope}.tsv").read_bytes()
        rows = parse(data)
        if any(row[0] != scope for row in rows):
            raise ValueError("Mixed example scopes in " + scope)
        parts.append(data.removeprefix(HEADER.encode()))
    data = HEADER.encode() + b"".join(parts)
    rows = parse(data)
    totals = Counter((row[0], row[6] != "reject") for row in rows)
    if (totals != {("admission", True): 145, ("admission", False): 183,
                   ("vote", True): 14 if full else 5, ("vote", False): 47 if full else 40}
            or sum(row[9] == "yes" for row in rows) != 28):
        raise ValueError("The per-case decisions differ from the expected totals")
    return data


def confirm(data: bytes, expected: str) -> None:
    if sha256(data).hexdigest() != expected:
        raise ValueError("Per-case evidence differs from the replay")
    parse(data)
