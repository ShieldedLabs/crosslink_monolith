"""Check a fixed round gap, its service assumptions and two guided Tenderlink endpoints."""

import argparse
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from checks import engine_capture, expect, tlc
from voting.check import replay, rows

CASES = (
    "guided_fixed_round_repair_resumes_after_session_replacement",
    "guided_round_catchup_across_request_and_reply_loss",
    "guided_round_catchup_via_predecessor_requires_precommit_timeout",
)
FAULTS = ("Status", "Request", "Offer", "Deliver", "Process", "Bare", "Timer")


def model(name):
    return tlc(HERE / "Pull.tla", HERE / f"{name}.cfg", HERE.parent / "spec/RoundProgress.tla",
               HERE.parent / "spec/Voting.tla")


def controls():
    for name in FAULTS:
        result = model(name)
        # Progress checks CatchesUp. A parse error, deadlock or
        # invariant violation must never count as a liveness counterexample.
        if (result.returncode != 13 or "Temporal properties were violated" not in result.stdout
                or "Back to state" not in result.stdout):
            raise SystemExit(f"{result.stdout}\nMissing liveness counterexample for {name}")
        print(f"{name}: infinite counterexample detected", flush=True)


def endpoints():
    data = rows(engine_capture(CASES, "TALLY_TRACE")["TALLY_TRACE"])
    # Signer 1 is behind. The first two schedules replace a session: withheld
    # HELLO leaves it behind, and current HELLO/status permits a new repair.
    # Four loss schedules then deliver a complete jump, the next loses every
    # reply, and the last bridges via the previous round.
    jumps = [(r["me"], r["new"]) for r in data if r["old"] != r["new"]]
    if jumps != [(2, 7), (2, 7), (1, 7)] + [(2, 7), (1, 7)] * 4 + [(2, 7), (2, 6), (1, 6)]:
        raise ValueError(f"missing or unexpected guided jumps: {jumps}")
    if not any(r["me"] == 1 and r["old"] == 0 and r["new"] == 6
               and r["counts"]["C"]["quorum"] for r in data):
        raise ValueError("missing predecessor quorum")
    replay(data, "Guided exchange")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--model-only", action="store_true")
    mode.add_argument("--controls-only", action="store_true")
    mode.add_argument("--engine-only", action="store_true")
    args = parser.parse_args()
    if not args.controls_only and not args.engine_only:
        expect(model("Baseline"), "Catch-up with fair service", states=2852)
    if not args.model_only and not args.engine_only:
        controls()
    if not args.model_only and not args.controls_only:
        endpoints()


if __name__ == "__main__":
    main()
