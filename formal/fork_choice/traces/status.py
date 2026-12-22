"""Join block-status reads to actual finalized paths by marker hash."""

from pathlib import Path
import re
import sys

from contract import check_admissions

HASH = r"[0-9a-f]{64}"
ANSWER = r"Finalized|NotYetFinalized|CantBeFinalized"


def status_rows(writer, text):
    if not text.startswith("BlockStatus 1\n") or not text.endswith("\n"):
        raise ValueError("wrong block status header or truncated read")
    paths = {r["fin"]: r["finalized"] for r in writer}
    rows = []
    for n, line in enumerate(text.splitlines()[1:], 1):
        if not re.fullmatch(rf"{n} {HASH} (?:-|{HASH}) (?:{ANSWER})", line):
            raise ValueError(f"invalid block status read {n}")
        _, query, marker, answer = line.split()
        if marker not in paths:
            raise ValueError(f"unobserved marker at read {n}")
        rows.append(dict(sequence=n, query=query, finalized=paths[marker], answer=answer))
    if not rows:
        raise ValueError("no block status reads")
    return rows


def status_contract(trace, status, log):
    """The binary scene waits for each write before querying the reader."""
    from replay import transitions

    output, _, commits = check_admissions(trace, log)
    writer = transitions(trace, "S1")
    actual = status_rows(writer, status)
    expected = []
    seen = set()
    for line in output.splitlines():
        load = re.fullmatch(rf" +P +LOAD_POW \(\d+ - ({HASH}), parent: {HASH}\)", line)
        if load:
            seen.add(load[1])
        read = re.fullmatch(rf" +P +EXPECT_POW_BLOCK_FINALITY \(({HASH}) => Some\(({ANSWER})\)\)", line)
        if read:
            expected.append((read[1], writer[len(seen)]["finalized"], read[2]))
    if expected != [(r["query"], r["finalized"], r["answer"]) for r in actual]:
        raise ValueError("status probe differs from the ordered queries, writer markers or answers")

    # Require a genuine competing block at the marker's height, plus both
    # ends of the ancestry test. Do not count an unknown block as a sibling.
    heights = {block: int(h) for h, block, _ in commits}
    if not (any(not path for _, path, _ in expected)
            and any(path and q == path[-1] for q, path, _ in expected)
            and any(q in path[:-1] for q, path, _ in expected)
            and any(path and heights.get(q) == len(path)-1 and q != path[-1]
                    for q, path, _ in expected)):
        raise ValueError("missing pre-activation, marker, ancestor or same-height fork query")
    print(f"Matched {len(actual)} reads to ordered queries, responses and writer markers.")


if __name__ == "__main__":
    status_contract(*(Path(p).read_text() for p in sys.argv[1:]))
