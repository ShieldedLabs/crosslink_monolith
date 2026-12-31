"""Check P-066 against the journal model and Zebra's simulated power losses."""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from typing import NamedTuple

HERE = Path(__file__).resolve().parent
SPEC = HERE.parent / "spec/Checkpoint.tla"
sys.path.insert(0, str(HERE.parent))
from checks import ROOT, cargo, expect, tla, tlc

TEST = "new_network::signing_image::tests::a_crash_anywhere_leaves_the_old_image_or_the_new_one"
SEED, CASES = 342061, 128


class Crash(NamedTuple):
    case: int
    step: int
    old: bytes | None
    proposed: bytes
    confirmed: bool
    recovered: bytes | None


def capture():
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "checkpoint.trace"
        env = dict(os.environ, CHECKPOINT_TRACE=str(path),
                   CROSSLINK_FUZZ_SEED=str(SEED), CROSSLINK_FUZZ_CASES=str(CASES))
        result = subprocess.run(
            cargo("test", "-p", "zebra-state", "--lib", TEST, "--", "--exact", "--test-threads=1"),
            cwd=ROOT / "zebra-crosslink", env=env, text=True, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, timeout=1800,
        )
        if result.returncode or f"{TEST} ... ok" not in result.stdout:
            raise SystemExit(result.stdout)
        return path.read_text(encoding="ascii")


def parse(text):
    header, *body, end = text.splitlines()
    if header != f"Checkpoint 1 {SEED} {CASES}" or not body or not text.endswith("\n"):
        raise ValueError("wrong checkpoint run or empty trace")
    rows = []
    previous = (-1, -1)
    sizes = {}
    for line in body:
        case, step, ok, before, attempt, after = line.split()
        pos = int(case), int(step)
        if not (previous < pos and 0 <= pos[0] < CASES and 0 <= pos[1] < 79):
            raise ValueError(f"invalid or reordered checkpoint location {pos}")
        previous = pos
        proposed = bytes.fromhex(attempt)
        size = sizes.setdefault(pos[0], len(proposed))
        old = None if before == "-" else bytes.fromhex(before)
        recovered = None if after == "-" else bytes.fromhex(after)
        if not 1 <= size < 600 or ok not in ("true", "false") or any(
                b is not None and len(b) != size for b in (old, proposed, recovered)):
            raise ValueError(f"invalid checkpoint fields at {pos}")
        rows.append(Crash(*pos, old, proposed, ok == "true", recovered))
    marker, *totals = end.split()
    count, confirmed, new, old, redone = map(int, totals)
    if (marker != "End" or count != len(rows) or confirmed != sum(r.confirmed for r in rows)
            or confirmed + new + old != count or min(confirmed, new, old, redone) < 1 or redone > count):
        raise ValueError("incomplete trace or missing journal recovery")
    print(f"{count} crashes, {confirmed} confirmed, {new} new and {old} old after errors, "
          f"{redone} journal recoveries", flush=True)
    return rows, new


def replay(rows, label, violation=None):
    # The predicate uses only equality. Give each distinct byte string (and absence)
    # a distinct integer. Never ask the producer to classify the recovered image.
    ids = {None: 0}

    def image(data):
        return ids.setdefault(data, len(ids))

    records = [tla(dict(case=r.case, step=r.step, old=image(r.old), proposed=image(r.proposed),
                        confirmed=r.confirmed, recovered=image(r.recovered))) for r in rows]
    result = tlc(HERE / "CheckpointReplay.tla", HERE / "CheckpointReplay.cfg", SPEC, records=records)
    expect(result, label, states=len(rows), violation=violation)


def controls(text, rows):
    lines = text.splitlines()
    for broken in (lines[:-1], lines[:1] + lines[2:], lines[:2] + lines[1:]):
        try:
            parse("\n".join(broken) + "\n")
        except ValueError:
            continue
        raise AssertionError("accepted an incomplete or duplicated checkpoint trace")
    print("Rejected missing footer, missing observation and duplicate observation")

    first = next(r for r in rows if r.confirmed and r.old is None)
    saved = next(r for r in rows if r.confirmed and r.old and r.old != r.proposed)
    cut = next(r for r in rows if not r.confirmed and r.old
               and sum(a != b for a, b in zip(r.old, r.proposed)) >= 2)
    split = next(i + 1 for i, (a, b) in enumerate(zip(cut.old, cut.proposed)) if a != b)
    mixed = cut.old[:split] + cut.proposed[split:]
    for label, row, bad in [("Lost first image", first, None),
                            ("Lost acknowledged update", saved, saved.old),
                            ("Mixed image after error", cut, mixed)]:
        replay([row._replace(recovered=bad)], label, violation="RestoredCheckpoint")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--model-only", action="store_true")
    mode.add_argument("--storage-only", action="store_true")
    mode.add_argument("--controls-only", action="store_true")
    mode.add_argument("--replay", type=Path)
    args = parser.parse_args()
    if not (args.storage_only or args.controls_only or args.replay):
        result = tlc(HERE / "CheckpointCases.tla", HERE / "CheckpointCases.cfg", SPEC)
        expect(result, "Two-region checkpoint replacement", states=288)
    if not args.model_only:
        text = args.replay.read_text(encoding="ascii") if args.replay else capture()
        rows, expected_new = parse(text)
        if not args.controls_only:
            replay(rows, "Zebra checkpoint recovery")
            # Either outcome satisfies P-066 after an error. Check that the probe
            # preserved which one actually occurred using the Rust test's tally.
            if sum(not r.confirmed and r.recovered == r.proposed for r in rows) != expected_new:
                raise ValueError("trace disagrees with the simulator's recovery counts")
        if not (args.storage_only or args.replay):
            controls(text, rows)


if __name__ == "__main__":
    main()
