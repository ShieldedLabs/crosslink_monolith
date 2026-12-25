"""Read completed instruction outcomes and lifetime boundaries from the node harness."""

import json
import re


def ordered_observations(timing, log, test_name):
    """Return ordered instruction observations and (index, mode) restart pairs."""
    if not timing.endswith("\n"):
        raise ValueError("truncated harness observations")
    records = [json.loads(line) for line in timing.splitlines()]
    if not records or not all(isinstance(r, dict) for r in records):
        raise ValueError("malformed harness observations")
    *instructions, end = records
    run, test = end.get("run"), end.get("test")
    if (not isinstance(run, str) or not isinstance(test, str)
            or test.rsplit("::", 1)[-1] != test_name
            or end.get("type") != "test" or end.get("passed") is not True
            or end.get("failed_count") != 0):
        raise ValueError("harness results lack a passing completion for the requested test")
    for row in instructions:
        accepted, message = row.get("accepted"), row.get("message")
        if (row.get("type") != "instr" or row.get("failed") is not False
                or row.get("run") != run or row.get("test") != test
                or not isinstance(row.get("kind"), str)
                or type(row.get("should_fail")) is not bool
                or "accepted" not in row or "message" not in row
                or (accepted is not None and type(accepted) is not bool)
                or (message is not None and not isinstance(message, str))
                or (accepted is None) != (message is None)):
            raise ValueError("harness observations mix runs or contain an invalid instruction outcome")

    restarts = [(int(index), mode) for index, mode in re.findall(
        r"^RESTART at instruction (\d+): (aborting|exiting)$", log, re.M
    )]
    boundaries = {index for index, _ in restarts}
    indices = [r.get("index") for r in instructions]
    if (not indices or any(type(i) is not int for i in indices)
            or [i for i, _ in restarts] != sorted(boundaries)
            or any(not 0 <= i < indices[-1] for i in boundaries)
            or len(indices) + len(boundaries) != indices[-1] + 1
            or indices != [i for i in range(indices[-1] + 1) if i not in boundaries]
            or end.get("instr_count") != indices[-1] - max(boundaries, default=-1)):
        raise ValueError("harness observations have missing, duplicated or reordered instructions")
    return instructions, restarts
