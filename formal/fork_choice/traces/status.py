"""Join block-status reads to actual finalized paths by marker hash."""

import argparse
import json
from pathlib import Path
import re

from contract import check_admissions
from harness_observations import ordered_observations
from replay import sealed_rows

HASH = r"[0-9a-f]{64}"
ANSWER = r"Finalized|NotYetFinalized|CantBeFinalized"
LOAD_POW = re.compile(rf"LOAD_POW \(\d+ - ({HASH}), parent: {HASH}\)")
LOAD_POS = re.compile(rf"LOAD_POS \({HASH}, snapshot: {HASH}, hdrs: \[({HASH}) \.\. {HASH}\]\)")


def status_rows(writer, text):
    header, _, body = text.partition("\n")
    if header == "BlockStatus 2":
        body = sealed_rows(body)
    elif header != "BlockStatus 1" or not body.endswith("\n"):
        raise ValueError("wrong block status header or truncated read")
    paths = {r["fin"]: r["finalized"] for r in writer}
    rows = []
    for n, line in enumerate(body.splitlines(), 1):
        if not re.fullmatch(rf"{n} {HASH} (?:-|{HASH}) (?:{ANSWER})", line):
            raise ValueError(f"invalid block status read {n}")
        _, query, marker, answer = line.split()
        if marker not in paths:
            raise ValueError(f"unobserved marker at read {n}")
        rows.append(dict(sequence=n, query=query, finalized=paths[marker], answer=answer))
    if not rows:
        raise ValueError("no block status reads")
    return rows


def observed_status_answers(timing, log, mode, count=450):
    instructions, restarts = ordered_observations(timing, log, "crosslink_test_basic_finality")
    if restarts or json.loads(timing.splitlines()[0])["run"] != f"s1-status-trace-{mode}":
        raise ValueError("expected one lifetime of the selected block status recorder mode")
    warning = "cannot open block status trace"
    if log.count(warning) != int(mode == "open-failure"):
        raise ValueError("missing or unexpected block status recorder open failure")
    answers = []
    for row in instructions:
        if row["kind"] != "EXPECT_POW_BLOCK_FINALITY":
            continue
        answer = re.fullmatch(
            rf"PoW block finality at hash=({HASH}), height=(?:None|Some\(Height\(\d+\)\)): "
            rf"expected Some\(({ANSWER})\), actually Some\(({ANSWER})\)",
            row["message"] or "",
        )
        if row["should_fail"] or row["accepted"] is not True or answer is None or answer[2] != answer[3]:
            raise ValueError(f"missing or wrong read-service response at instruction {row['index']}")
        answers.append((row["index"], answer[1], answer[3]))
    if len(answers) != count:
        raise ValueError(f"expected {count} actual block status responses")
    return answers


def compare_recorder_modes(on, off, failed):
    writer, log, timing = on
    expected = observed_status_answers(timing, log, "on")
    for mode, (other_writer, other_log, other_timing) in (("off", off), ("open-failure", failed)):
        if other_writer != writer:
            raise ValueError(f"writer state differs with block status recorder {mode}")
        if observed_status_answers(other_timing, other_log, mode) != expected:
            raise ValueError(f"ordered block status responses differ with recorder {mode}")
    print(f"Matched {len(expected)} actual responses and the writer history across three recorder modes.")


def status_overlap_contract(trace, witness):
    """Check one RPC sampled before a switch and returned after it, with fin unset."""
    try:
        before, after, reads = (witness[key] for key in ("before", "after", "reads"))
        old, new, sibling = before["tip"], after["tip"], after["at_old_height"]
        expected = [(old, "NotYetFinalized"), (old, "CantBeFinalized"), (sibling, "NotYetFinalized")]
        observed = [(read["hash"], read["answer"]) for read in reads]
        first = reads[0]
        order = [before["at_ns"], first["start_ns"], witness["sampled_ns"], after["at_ns"],
                 first["end_ns"], *[t for r in reads[1:] for t in (r["start_ns"], r["end_ns"])]]
        if (len({old, new, sibling}) != 3 or any(not re.fullmatch(HASH, h) for h in (old, new, sibling))
                or before["fin"] is not None or after["fin"] is not None or observed != expected):
            raise ValueError("wrong pre-switch or post-switch RPC evidence")
        if any(type(t) is not int or t < 0 for t in order) or order != sorted(set(order)):
            raise ValueError("the sampled request did not span the observed switch")
    except (KeyError, TypeError, IndexError) as error:
        raise ValueError("incomplete concurrent RPC evidence") from error
    actual = [(row["query"], row["answer"]) for row in status_rows([dict(fin="-", finalized=[])], trace)]
    if actual != observed:
        raise ValueError("status rows differ from the concurrent RPC results")


def basic_finality_markers(instructions, parents):
    """This scene extends the best chain with one citation after each imported TFC."""
    markers = ["-"]
    seen = set()
    pending = None
    decisions = 0
    for line in instructions:
        if load := LOAD_POW.fullmatch(line):
            child = load[1]
            if child not in seen:
                seen.add(child)
                markers.append(pending if pending is not None else markers[-1])
                pending = None
        elif decision := LOAD_POS.fullmatch(line):
            if pending is not None or decision[1] not in seen:
                raise ValueError("imported decision lacks its earlier PoW input or citation")
            pending = parents[decision[1]]
            decisions += 1
    if pending is not None or decisions != 6:
        raise ValueError("expected six successively cited decisions in the basic finality scene")
    return markers


def status_contract(trace, status, log, timing=None):
    """The binary scene waits for each write before querying the reader."""
    from replay import transitions

    output, _, commits = check_admissions(trace, log)
    writer = transitions(trace, "S1")
    actual = status_rows(writer, status)
    expected = []
    ordered = []
    seen = set()
    unknown = False
    descendant = False
    sibling = False
    parents = {child: parent for _, child, parent in commits}
    heights = {child: int(height) for height, child, _ in commits}
    genesis = commits[0][2]
    instructions = re.findall(r"^ +P +(.+)$", output, re.M)
    if timing is not None and basic_finality_markers(instructions, parents) != [row["fin"] for row in writer]:
        raise ValueError("writer markers differ from the expected citation boundaries")
    for index, line in enumerate(instructions):
        load = LOAD_POW.fullmatch(line)
        if load:
            seen.add(load[1])
        read = re.fullmatch(rf"EXPECT_POW_BLOCK_FINALITY \(({HASH}) => Some\(({ANSWER})\)\)", line)
        if read:
            query, answer = read.groups()
            path = writer[len(seen)]["finalized"]
            expected.append((query, path, answer))
            ordered.append((index, query, answer))
            unknown |= query not in seen and query != genesis and answer == "CantBeFinalized"
            sibling |= bool(path) and query in seen and query != path[-1] and heights[query] == len(path) - 1
            if path and query in seen and answer == "NotYetFinalized":
                parent = parents[query]
                while parent != path[-1] and parent in parents:
                    parent = parents[parent]
                descendant |= parent == path[-1]
    if timing is not None and observed_status_answers(timing, log, "on") != ordered:
        raise ValueError("actual read-service responses differ from the instruction summary")
    if expected != [(r["query"], r["finalized"], r["answer"]) for r in actual]:
        raise ValueError("status probe differs from the ordered queries, writer markers or answers")

    # Require a genuine competing block at the marker's height, plus both
    # ends of the ancestry test. Do not count an unknown block as a sibling.
    if not (any(not path for _, path, _ in expected)
            and any(path and q == path[-1] for q, path, _ in expected)
            and any(q in path[:-1] for q, path, _ in expected)
            and sibling and unknown and descendant):
        raise ValueError("missing absent marker, marker, ancestor, sibling, descendant or unknown query")
    print(f"Matched {len(actual)} reads to ordered queries, responses and writer markers.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trace", type=Path)
    parser.add_argument("status", type=Path)
    parser.add_argument("log", type=Path)
    parser.add_argument("--timings", type=Path)
    parser.add_argument("--off", type=Path, nargs=3, metavar=("WRITER", "LOG", "TIMINGS"))
    parser.add_argument("--open-failure", type=Path, nargs=3, metavar=("WRITER", "LOG", "TIMINGS"))
    args = parser.parse_args()
    if (args.off or args.open_failure) and not (args.off and args.open_failure and args.timings):
        parser.error("recorder controls require --timings, --off, and --open-failure")
    on = args.trace.read_text(), args.log.read_text(), args.timings.read_text() if args.timings else None
    status_contract(on[0], args.status.read_text(), on[1], on[2])
    if args.off:
        compare_recorder_modes(on, tuple(p.read_text() for p in args.off),
                               tuple(p.read_text() for p in args.open_failure))
