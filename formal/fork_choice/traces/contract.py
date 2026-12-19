"""Compare the writer hook to the binary harness's independently printed instructions."""

from pathlib import Path
import re
import sys


def contract(trace, log):
    # The three finality scenes use plain LOAD_POW for every successful admission.
    # Rejected and deferred instructions have a trailing flag list and are excluded.
    output = re.sub(r"\x1b\[[0-9;]*m", "", log)
    admitted = re.findall(
        r"^ +P +LOAD_POW \(([0-9]+) - ([0-9a-f]{64}), parent: ([0-9a-f]{64})\)$", output, re.M
    )
    # Bonded setup and scene P1 submit the same block. Only the first commits.
    admitted = list(dict.fromkeys(admitted))
    rows = [line.split() for line in trace.splitlines()[1:]]
    if not admitted or not rows or rows[0][:3] != ["1", "Initial", "0"]:
        raise ValueError("missing genesis observation or successful harness loads")
    if rows[0][3] != admitted[0][2]:
        raise ValueError("initial tip differs from first parent")
    commits = [tuple(row[2:5]) for row in rows[1:] if row[1] == "Commit"]
    if commits != admitted or len(rows) != len(admitted) + 1:
        raise ValueError("admission count, order or block identities differ")
    if trace.startswith("ForkChoice 2\n"):
        loaded = set(re.findall(r"^ +P +LOAD_POS \([0-9a-f]{64}, snapshot: ([0-9a-f]{64}),", output, re.M))
        cited = {row[-1] for row in rows[1:] if row[-1] != "-"}
        if not cited or not cited <= loaded:
            raise ValueError("expected snapshots from the harness's loaded certificates")
    for instruction, index in [("EXPECT_POW_TIP", 6), ("EXPECT_FINALIZED_TIP", 8)]:
        expected = re.findall(rf"^ +P +{instruction} \(([0-9a-f]{{64}})\)$", output, re.M)
        if expected != [rows[-1][index]]:
            raise ValueError(f"last writer observation disagrees with {instruction}")
    print(f"Matched {len(commits)} admitted blocks and both terminal hashes.")


if __name__ == "__main__":
    contract(Path(sys.argv[1]).read_text(), Path(sys.argv[2]).read_text())
