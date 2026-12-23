"""Compare the writer hook to the binary harness's independently printed instructions."""

from pathlib import Path
import re
import sys


def check_admissions(trace, log):
    # These scenes use plain LOAD_POW for every successful admission.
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
    return output, rows, commits


def activation_contract(trace, log):
    """Obtain bootstrap heights from the independent binary test instructions."""
    output, rows, commits = check_admissions(trace, log)
    settings = re.findall(
        r"^ +P +SET_PARAMS \(\d+ FromChain \{ activation_height: (\d+), roster_offset: (\d+), "
        r"finality_offset: (\d+) \}, roster \d+\)$", output, re.M)
    if len(settings) != 1:
        raise ValueError("expected one FromChain bootstrap configuration")
    h0, roster_offset, finality_offset = map(int, settings[0])
    h1, h2 = h0 + roster_offset, h0 + finality_offset
    # This scene loads a single chain up to h2 without any pointers.
    if len(commits) != h2 or any(
        row[2] != str(i) or row[4] != rows[i-1][3] or row[5:7] != row[2:4] or row[-1] != "-"
        for i, row in enumerate(rows[1:], 1)
    ):
        raise ValueError("expected an unbroken sequence of selected tips through h2")
    print(f"Matched {len(commits)} admissions, h1={h1}, h2={h2}.")
    return h1, h2


def contract(trace, log, series=False):
    output, rows, commits = check_admissions(trace, log)
    if trace.startswith("ForkChoice 2\n"):
        loaded = re.findall(r"^ +P +LOAD_POS \([0-9a-f]{64}, snapshot: ([0-9a-f]{64}),", output, re.M)
        cited = {row[-1] for row in rows[1:] if row[-1] != "-"}
        if not cited or not cited <= set(loaded):
            raise ValueError("expected snapshots from the harness's loaded certificates")
        if series:
            # Basic finality loads six decisions and extends best once per decision.
            # Each extension both cites and finalizes the newly loaded snapshot.
            finalized = re.findall(
                r"^ +P +EXPECT_POW_BLOCK_FINALITY \(([0-9a-f]{64}) => Some\(Finalized\)\)$", output, re.M)
            if (len(loaded) != 6 or not finalized or finalized[-1] != loaded[-1]
                    or [r[-1] for r in rows[-6:]] != loaded
                    or [r[8] for r in rows[-6:]] != loaded
                    or any(r[3] != r[6] for r in rows[-6:])):
                raise ValueError("expected six selected tips citing and finalizing successive decisions")
            print(f"Matched {len(commits)} admissions and six successive finality updates.")
            return
    for instruction, index in [("EXPECT_POW_TIP", 6), ("EXPECT_FINALIZED_TIP", 8)]:
        expected = re.findall(rf"^ +P +{instruction} \(([0-9a-f]{{64}})\)$", output, re.M)
        if expected != [rows[-1][index]]:
            raise ValueError(f"last writer observation disagrees with {instruction}")
    print(f"Matched {len(commits)} admitted blocks and both terminal hashes.")


if __name__ == "__main__":
    contract(Path(sys.argv[1]).read_text(), Path(sys.argv[2]).read_text(), series="--series" in sys.argv[3:])
