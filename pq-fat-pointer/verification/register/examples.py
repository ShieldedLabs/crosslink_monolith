"""Per-case records for deterministic public examples. No fixture contents or host paths."""
from __future__ import annotations

from collections import Counter
from hashlib import sha256
from pathlib import Path
import re
import subprocess

FILE = "examples.tsv"
HEADER = ("scope\tcase\tstatement_bytes\tinput_bytes\tstatement_sha256\tinput_sha256"
          "\texpected\tlean\trust\tpublic_screen\taeneas\tdisclosed_trace"
          "\troster_bytes\thint_bytes\tbody_bytes\n")


def header_expected(st: bytes) -> str:
    """Without reading any roster, signature or proof."""
    if len(st) != 238:
        return "reject"
    n = int.from_bytes(st[76:78], "little")
    mask = int.from_bytes(st[78:206], "little")
    ok = (any(st[64:72]) and st[75] >= 128 and 1 <= n <= 1024 and 0 < mask < 1 << n)
    return "eligible" if ok else "reject"


def check_headers(formal: Path, lean: list[str], paths: list[str]) -> list[str]:
    cmd = [*lean, "--run", "PublicCli.lean", *paths]
    values = subprocess.run(cmd, cwd=formal, text=True, stdout=subprocess.PIPE,
                            check=True).stdout.splitlines()
    for path, value in zip(paths, values, strict=True):
        if header_expected(Path(path).read_bytes()) != value:
            raise ValueError("Public statement screen disagreed with the expected result")
    return values


def describe(scope: str, name: str, statement: bytes, data: bytes, expected: str) -> list[str]:
    regions = ["-", "-", "-"]
    if scope == "admission" and expected != "reject":
        rows = 52 * int.from_bytes(statement[76:78], "little")
        hints = 80 * int.from_bytes(statement[78:206], "little").bit_count()
        regions = [str(rows), str(hints), str(len(data) - rows - hints)]
    return [scope, name, str(len(statement)), str(len(data)),
            sha256(statement).hexdigest(), sha256(data).hexdigest(), expected, *regions]


def record(path: Path | None, items: list[list[str]], results: dict[str, list[str]]) -> None:
    if path is None:
        return
    lines = [HEADER]
    models = results.get("Aeneas", ["outside"] * len(items))
    observed = zip(items, results["Lean"], results["Rust"], results["Header"], models, strict=True)
    for row, lean, rust, public, model in observed:
        traced = lean.endswith(" traced")
        lines.append("\t".join([*row[:7], lean.removesuffix(" traced"), rust, public, model,
                                 "yes" if traced else "no", *row[7:]]) + "\n")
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
        scope, label, st, size, a, b, want, lean, rust, public, model, trace, roster, hints, body = row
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
        if ((scope == "admission" and model not in (want, "skipped"))
                or (scope == "vote" and model != "outside")):
            raise ValueError("Unexpected extracted-model result for " + label)
        if (public not in ("reject", "eligible") or (public == "eligible" and st != "238")
                or (public == "reject" and want != "reject")):
            raise ValueError("Inconsistent public statement result for " + label)
        if want != "reject":
            if st != "238":
                raise ValueError("Expected a complete public statement")
            if scope == "vote":
                if want != "accept":
                    raise ValueError("Expected an application decision")
            elif not re.fullmatch("[1-9][0-9]*", want) or not int(want) <= int(size) <= 2**20:
                raise ValueError("Expected a bounded prefix offset")
        if scope == "admission" and want != "reject":
            if not all(re.fullmatch(r"0|[1-9][0-9]*", v) for v in (roster, hints, body)):
                raise ValueError("Missing proof region size for " + label)
            n, k = int(roster) // 52, int(hints) // 80
            if (not 1 <= k <= n <= 1024 or int(roster) != 52*n or int(hints) != 80*k or
                    int(want) != 52*n + 80*k or int(size) != int(want) + int(body)):
                raise ValueError("Invalid proof region boundaries for " + label)
        elif (roster, hints, body) != ("-", "-", "-"):
            raise ValueError("Only an admitted proof can have returned regions")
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
    headers = Counter((row[0], row[9]) for row in rows)
    if headers != {("admission", "eligible"): 283, ("admission", "reject"): 45,
                   ("vote", "eligible"): 55 if full else 40, ("vote", "reject"): 6 if full else 5}:
        raise ValueError("Unexpected totals for the public statement screen")
    if (totals != {("admission", True): 145, ("admission", False): 183,
                   ("vote", True): 14 if full else 5, ("vote", False): 47 if full else 40}
            or sum(row[11] == "yes" for row in rows) != 28
            or sum(row[10] == "reject" for row in rows) != 178
            or sum(row[10].isdecimal() for row in rows) != 134):
        raise ValueError("The per-case decisions differ from the expected totals")
    return data


def confirm(data: bytes, expected: str) -> None:
    if sha256(data).hexdigest() != expected:
        raise ValueError("Per-case evidence differs from the replay")
    parse(data)
