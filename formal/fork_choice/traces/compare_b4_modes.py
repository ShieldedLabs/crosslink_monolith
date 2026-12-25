"""Compare application effects across the three B4 recorder modes."""

import argparse
from itertools import zip_longest
import json
from pathlib import Path

from participation import harness_effects


MODES = ("on", "off", "open-failure")
SCENES = {"drop": "depth-stop", "parked": "parked-decision", "signing": "live-signing"}


def compare(witnesses, scene="drop"):
    if witnesses.keys() != set(MODES):
        raise ValueError("expected exactly the on, off and open-failure witnesses")
    label = SCENES[scene]
    captures = {}
    for mode, (timings, log) in witnesses.items():
        restarts, effects = harness_effects(timings, log, scene)
        if json.loads(timings.splitlines()[0]).get("run") != f"b4-{label}-trace-{mode}":
            raise ValueError(f"wrong harness run for trace {mode}")
        failures = log.count("cannot start BFT finality trace")
        if failures != (len(restarts) + 1 if mode == "open-failure" else 0):
            raise ValueError(f"unexpected recorder open diagnostics for trace {mode}")
        captures[mode] = restarts, effects
    enabled_restarts, enabled_effects = captures["on"]
    for mode in MODES[1:]:
        restarts, effects = captures[mode]
        if restarts != enabled_restarts:
            raise ValueError(f"B4 {label} restart positions differ with trace {mode}")
        for before, after in zip_longest(enabled_effects, effects):
            if before != after:
                raise ValueError(
                    f"B4 {label} harness effects differ with trace {mode}: "
                    f"on={before!r}, {mode}={after!r}"
                )
    print(f"B4 {label} harness effects agree with tracing on, off and failing to open.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("witness", type=Path, nargs=6,
                        metavar="PATH", help="timings and log for on, off, and open failure")
    parser.add_argument("--scene", choices=SCENES, default="drop")
    args = parser.parse_args()
    compare({
        mode: (args.witness[2 * i].read_text(), args.witness[2 * i + 1].read_text())
        for i, mode in enumerate(MODES)
    }, args.scene)
