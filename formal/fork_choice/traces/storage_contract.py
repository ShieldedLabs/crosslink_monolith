"""Compare every L2 probe in crosslink_fin_survives_restarts with the binary test log."""

from pathlib import Path
import re
import sys

from replay import storage_rows


def storage_contract(trace, log):
    output = re.sub(r"\x1b\[[0-9;]*m", "", log)
    blocks = {key: f"{height}:{key}" for height, key in re.findall(
        r"^ +P +LOAD_POW \(([0-9]+) - ([0-9a-f]{64}),", output, re.M)}
    snapshots = re.findall(r"^ +P +LOAD_POS \([0-9a-f]{64}, snapshot: ([0-9a-f]{64}),", output, re.M)
    tips = re.findall(r"^ +P +EXPECT_FINALIZED_TIP \(([0-9a-f]{64})\)$", output, re.M)
    restarts = re.findall(r"^RESTART at instruction \d+: (\w+)$", output, re.M)
    if (len(set(snapshots)) != 3 or len(snapshots) != 3 or tips != [snapshots[-1]] * 3
            or restarts != ["aborting", "exiting"] or not set(snapshots) <= blocks.keys()):
        raise ValueError("missing expected finality advances, tip checks or restarts")

    # The fixture advances once per snapshot. The contract checks coverage and
    # identity. TLC independently checks whether the write was durable in time.
    expected = [("Load", "-")]
    for key in snapshots:
        expected.extend((event, blocks[key]) for event in ("Write", "Cache", "Notify"))
    for key in tips[1:]:
        expected.extend((event, blocks[key]) for event in ("Load", "Cache", "Notify"))
    actual = [("Write" if r["event"] in {"Written", "Synced"} else r["event"], r["marker"])
              for r in storage_rows(trace)]
    if actual != expected:
        raise ValueError("storage trace differs from expected database, cache or watch observations")
    print("Matched three advances and two restart publications to the harness.")


if __name__ == "__main__":
    storage_contract(Path(sys.argv[1]).read_text(), Path(sys.argv[2]).read_text())
