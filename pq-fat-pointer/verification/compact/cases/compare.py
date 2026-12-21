#!/usr/bin/env python3
"""Compare canonical public transcript tapes and require actual native decisions."""
import csv
import hashlib
import os
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ACCESS = HERE.parents[1] / "protocol" / "public-access"
sys.dont_write_bytecode = True
sys.path.insert(0, str(ACCESS))
from public import STEMS, check_view, require, stage  # noqa: E402


def compare(driver, fixtures, dest):
    dest.mkdir()
    public = dest / "public"
    stage(fixtures, public)
    views = dest / "observed"
    views.mkdir()
    output = subprocess.check_output(
        [driver, public, views], text=True,
        env={**os.environ, "RAYON_NUM_THREADS": "6"},
    )
    reference = {r["fixture"]: r for r in csv.DictReader(
        (ACCESS / "events.tsv").read_text().splitlines(), delimiter="\t")}
    require(set(reference) == set(STEMS), "incomplete reference")
    require(len(output.splitlines()) == len(STEMS), "incomplete report")
    report = ["fixture\tseats\tsigners\tdecisions\tevents\tview_sha256"]
    for stem, line in zip(STEMS, output.splitlines(), strict=True):
        row = reference[stem]
        require(line.split("\t") == [stem, row["seats"], row["signers"], "52"], line)
        view = (views / (stem + ".view")).read_bytes()
        digest = hashlib.sha256(view).hexdigest()
        require(digest == row["view_sha256"], f"changed event tape for {stem}")
        parsed = check_view((public / (stem + ".public")).read_bytes(),
                            (public / (stem + ".v4")).read_bytes(), view)
        require(str(parsed[-2]) == row["events"], f"event count {stem}")
        report.append(f"{line}\t{row['events']}\t{digest}")
    data = "\n".join(report) + "\n"
    (dest / "agreement.tsv").write_text(data)
    print(data, end="")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("usage: compare.py NATIVE_BINARY FIXTURES NEW_DIRECTORY")
    compare(*(Path(x).resolve() for x in sys.argv[1:]))
