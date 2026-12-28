"""Compare receiver admissions with the independently reconstructed disk prefix."""
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from checks import check_lean_file, expect, tla, tlc


def model():
    expect(tlc(HERE / "Handover.tla", HERE / "Handover.cfg", HERE / "HandoverRule.tla"),
           "bounded archive and live availability under weak fairness")


def replay(rows):
    return tlc(HERE / "HandoverReplay.tla", HERE / "HandoverReplay.cfg",
               HERE / "HandoverRule.tla", records=[tla(row) for row in rows])


def check_handover(events, reopened):
    rows = []
    for (source, height, identity), (disk_height, disk_id) in zip(events, reopened, strict=True):
        if not all(re.fullmatch(r"[0-9a-f]{64}", value) for value in (identity, disk_id)):
            raise ValueError("handover evidence requires canonical decision hashes")
        rows.append(dict(source=source, height=height, decisionId=identity,
                         reopenedHeight=disk_height, reopenedId=disk_id))
    expect(replay(rows), "archive to live handover and durable prefix", states=4)
    faults = {
        "skipped boundary height": rows[:2] + rows[3:],
        "duplicate height substituted for the third admission": [rows[0], rows[1], rows[1], rows[3]],
        "archive substituted for engine": rows[:-1] + [dict(rows[-1], source="Fetched")],
        "old durable identity at handover": rows[:-1] + [dict(rows[-1], reopenedId=rows[-2]["decisionId"])],
    }
    for label, changed in faults.items():
        expect(replay(changed), label, violation="ObservedHandover")


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lean-only", action="store_true")
    if parser.parse_args().lean_only:
        check_lean_file(HERE / "Handover.lean", ["eventuallyComplete", "missingBoundary", "noService"])
        print("Lean checked finite handover completion and both missing-premise results")
    else:
        model()
