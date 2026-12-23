"""Replay the outcomes of opening real Zebra and Tenderlink checkpoint files."""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
SPEC = HERE.parent / "spec/ImageValidation.tla"
sys.path.insert(0, str(HERE.parent))
from checks import ROOT, cargo, expect, tla, tlc

TEST = "new_network::signing_image::tests::durable_store_reopens_from_the_files"
# Classify the input fixtures independently of the observed return value.
# The third field describes the expected bytes *after* journal recovery.
FIXTURES = {
    "Absent": ("Absent", "Absent", False),
    "Intact": ("Ours", "Absent", True),
    "WrongKey": ("Foreign", "Absent", True),
    "Short": ("Damaged", "Absent", False),
    "Orphan": ("Absent", "Ours", False),
    "ForeignJournal": ("Ours", "Foreign", True),
    "Torn": ("Ours", "Torn", True),
    "BadHeader": ("Damaged", "Ours", True),
    "Metadata": ("Ours", "Absent", False),
    "Body0": ("Ours", "Absent", False),
    "Body1": ("Ours", "Absent", False),
    "Body2": ("Ours", "Absent", False),
    "Unrepaired": ("Ours", "Torn", False),
    "Repaired": ("Ours", "Ours", True),
}


def capture():
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "validation.trace"
        run = subprocess.run(
            cargo("test", "-p", "zebra-state", "--lib", TEST, "--", "--exact"),
            cwd=ROOT / "zebra-crosslink", text=True, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, timeout=1800, env=dict(os.environ, IMAGE_VALIDATION_TRACE=str(path)),
        )
        if run.returncode or f"{TEST} ... ok" not in run.stdout:
            raise SystemExit(run.stdout)
        return path.read_text(encoding="ascii")


def parse(text):
    lines = text.splitlines()
    if not lines or lines[0] != "ImageValidation 1" or not text.endswith("\n"):
        raise ValueError("missing image validation header or incomplete trace")
    rows = {}
    for line, name in zip(lines[1:], FIXTURES, strict=True):
        label, result = line.split()
        if label != name or result not in ("Load", "Reject", "Empty"):
            raise ValueError(f"invalid observation for {name}")
        header, journal, intact = FIXTURES[name]
        rows[name] = dict(header=header, journal=journal, intact=intact, result=result)
    return rows


# Each case is an initial state with a self-loop. Depth-first search needs
# no remote fingerprint server. Require TLC to report full completion.
def replay(rows, label, fault=False):
    result = tlc(HERE / "ImageReplay.tla", HERE / "ImageReplay.cfg", SPEC,
                 records=list(map(tla, rows)), dfid=3)
    expect(result, label, states=len(rows), violation="ValidatedImages" if fault else None)


def controls(text, rows):
    for name, result in [("WrongKey", "Load"), ("Body1", "Empty"),
                         ("ForeignJournal", "Load"), ("Repaired", "Reject")]:
        replay([dict(rows[name], result=result)], f"{name} returned {result}", fault=True)
    for name in rows:
        try:
            parse(text.replace(f"{name} {rows[name]['result']}\n", "", 1))
        except ValueError:
            continue
        raise AssertionError(f"accepted missing observation for {name}")
    print(f"Rejected all {len(rows)} single omissions")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--model-only", action="store_true")
    mode.add_argument("--storage-only", action="store_true")
    mode.add_argument("--controls-only", action="store_true")
    mode.add_argument("--replay", type=Path)
    args = parser.parse_args()
    if not (args.storage_only or args.controls_only or args.replay):
        model = tlc(HERE / "ImageCases.tla", HERE / "ImageCases.cfg", SPEC, dfid=3)
        expect(model, "Checkpoint admission outcomes", states=32)
    if not args.model_only:
        text = args.replay.read_text(encoding="ascii") if args.replay else capture()
        rows = parse(text)
        if not args.controls_only:
            replay(rows.values(), "Zebra and Tenderlink file validation")
        if not (args.storage_only or args.replay):
            controls(text, rows)
