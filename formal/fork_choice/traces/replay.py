"""Replay a prefix of a single writer's FC-S001 observations with TLC."""

import argparse
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent


def observations(text):
    """Validate raw identities and rebuild paths. Leave membership entirely to TLA+."""
    if not text.endswith("\n") or not text.startswith("FC-S001 1\n"):
        raise ValueError("wrong trace header or partial final row")
    heights, parents = {}, {}
    rows = []
    skipped = 0

    def height(token):
        if not re.fullmatch(r"0|[1-9][0-9]{0,9}", token) or int(token) > 2**32 - 1:
            raise ValueError(f"invalid height at observation {number}")
        return int(token)

    def block(key, h):
        if h < 0 or not re.fullmatch("[0-9a-f]{64}", key) or heights.setdefault(key, h) != h:
            raise ValueError(f"invalid hash or inconsistent height at observation {number}")

    def edge(child, parent):
        block(parent, heights[child] - 1)
        if parents.setdefault(child, parent) != parent:
            raise ValueError(f"conflicting parents at observation {number}")

    for number, line in enumerate(text.splitlines()[1:], 1):
        fields = line.split()
        if len(fields) < 5 or fields[0] != str(number):
            raise ValueError(f"missing or malformed observation {number}")
        if fields[1] == "Initial" and number == 1:
            rest = fields[2:]
        elif fields[1] == "Commit" and number > 1 and len(fields) >= 8:
            block(fields[3], height(fields[2]))
            edge(fields[3], fields[4])
            rest = fields[5:]
        else:
            raise ValueError(f"expected Initial then Commit at observation {number}")

        tip_height, tip, *marker = rest
        block(tip, height(tip_height))
        if marker == ["-"]:
            if rows:
                raise ValueError(f"marker missing after initialization at observation {number}")
            skipped += 1
            continue
        if len(marker) < 2:
            raise ValueError(f"missing marker at observation {number}")
        h, fin, *links = marker
        floor = height(h)
        block(fin, floor)
        child = tip
        for parent in links:
            if heights[child] <= floor:
                raise ValueError(f"extra ancestry at observation {number}")
            edge(child, parent)
            child = parent

        # Stop on height alone. Never use the expected fin hash as a parent.
        path = []
        child = tip
        while heights[child] >= floor:
            path.append(child)
            if heights[child] == floor:
                break
            if child not in parents:
                raise ValueError(f"incomplete ancestry at observation {number}")
            child = parents[child]
        rows.append((number, list(reversed(path)), fin))

    if not rows:
        raise ValueError("no observations with defined fin")
    return rows, skipped


def replay(text):
    rows, skipped = observations(text)
    print(f"Checking {len(rows)} observations. Skipped {skipped} before fin was defined.")
    records = []
    for number, path, fin in rows:
        chain = ", ".join(f'"{key}"' for key in path)
        records.append(f'[sequence |-> {number}, chain |-> <<{chain}>>, fin |-> "{fin}"]')
    with tempfile.TemporaryDirectory() as tmp:
        for path in (HERE.parent / "spec/FinalizedPrefix.tla", HERE / "WriterReplay.tla",
                     HERE / "WriterReplay.cfg"):
            shutil.copy(path, tmp)
        data = ",\n".join(records)
        (Path(tmp) / "Replay.tla").write_text(
            "---- MODULE Replay ----\nEXTENDS WriterReplay\n"
            f"Observations == <<\n{data}\n>>\n====\n"
        )
        result = subprocess.run(
            [shutil.which("tlc") or "tlc", "-workers", "1", "-config", "WriterReplay.cfg", "Replay.tla"],
            cwd=tmp, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=120,
        )
    if result.returncode and "Invariant ObservedF1 is violated." in result.stdout:
        matches = re.findall(r"row = (\d+)", result.stdout)
        if matches:
            number, chain, fin = rows[int(matches[-1]) - 1]
            print(f"F1 violation at observation {number}: fin={fin}, chain={chain}")
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trace", type=Path)
    args = parser.parse_args()
    try:
        result = replay(args.trace.read_text())
    except (ValueError, OSError, subprocess.TimeoutExpired) as error:
        parser.error(str(error))
    print(result.stdout)
    raise SystemExit(result.returncode)
