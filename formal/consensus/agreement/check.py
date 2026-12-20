"""Check agreement in bounded rounds, complete engine traces and the Lean safety kernel."""

import argparse
from collections import defaultdict
from pathlib import Path

from history import HERE, execution, prove
from checks import engine_capture, expect, tla, tlc
from power import reduced
from choices.replay import check, require

SPEC = HERE.parent / "spec"
SOURCES = (SPEC / "Agreement.tla", SPEC / "Voting.tla")
CASES = ("replacement_and_two_decision_rounds", "later_certificate_unlocks_a_conflicting_prevote")


def model():
    # The fault bound suffices for safety. Exceeding it does not alone give
    # a counterexample. At 3+1+1+1 a strict quorum still needs two honest seats.
    for name, count in (("Baseline", 2220), ("Overlap", 1188)):
        expect(tlc(HERE / "Rounds.tla", HERE / f"{name}.cfg", *SOURCES), name, states=count)
    for name, failure in (("Equality", "Unique"), ("Excess", "Unique"),
                          ("Forget", "Barrier"), ("Unbacked", "Backed")):
        expect(tlc(HERE / "Rounds.tla", HERE / f"{name}.cfg", *SOURCES), name, violation=failure)


def replay(traces):
    def record(trace):
        # The hint is only needed for checking authority to escape a lock in Lean.
        events = [{k: v for k, v in e.items() if k != "prior"} for e in trace["events"]]
        return tla(dict(trace, events=events, weights=reduced(tuple(trace["weights"]))))

    return tlc(HERE / "AgreementReplay.tla", HERE / "Replay.cfg", *SOURCES,
               records=[record(t) for t in traces])


def replay_faults(trace):
    events = trace["events"]
    earlier = [e for e in events if e["round"] == 0]
    later = [e for e in events if e["round"] == 1]
    other = max(e["value"] for e in events) + 1
    conflicting = [dict(e, value=other) for e in later if e["phase"] != "E"]

    def reject(failure, rows):
        expect(replay([dict(trace, events=rows)]), failure, violation="Observed" + failure)

    reject("Unique", events + [e for e in conflicting if e["phase"] == "V"])
    reject("Backed", earlier + [e for e in conflicting if e["phase"] == "C"])
    reject("Barrier", earlier + [e for e in conflicting if e["phase"] == "V"])
    reject("Consistent", earlier + conflicting)
    reject("Outputs", events + [e for e in conflicting if e["phase"] == "D"])


def proof_faults(first, second):
    """Check that Lean rejects damaged inputs even before comparing decisions."""
    events = first["events"]
    v = next(e for e in events if e["phase"] == "V")
    d = next(e for e in events if e["phase"] == "D")
    yield dict(first, faulty=[1, 2])
    yield dict(first, events=[d, *events])
    yield dict(first, events=[v, *events])
    yield dict(first, events=[e for e in events if e is not v])
    yield dict(first, events=[dict(e, value=99) if e["phase"] == "C" else e for e in events])
    yield dict(first, events=[dict(e, round=0) if e["phase"] == "V" and e["round"] else e
                              for e in events])
    # Y (third seat) can switch only with the actual round-1 polka.
    yield dict(second, events=[dict(e, prior=None) if e["signer"] == 3 else e
                               for e in second["events"]])


def missing_signers(capture):
    """Drop an entire engine. The remaining local calls still look complete."""
    header, *rows = capture.splitlines(keepends=True)
    for seat, reason in (("1", "no earlier signature"), ("3", "missing correct engine")):
        damaged = header + "".join(line for line in rows if line.split()[3] != seat)
        try:
            execution(damaged, [0])
        except ValueError as exc:
            require(reason in str(exc), str(exc))
        else:
            raise ValueError(f"missing signer {seat} went unnoticed")
    print("Detected an unsupported vote and a missing signer", flush=True)


def engines():
    for name, rounds in zip(CASES, ([0, 1, 1], [2, 2, 2])):
        capture = engine_capture([name], "CHOICE_TRACE")["CHOICE_TRACE"]
        trace, choices = execution(capture, [0])
        if name == CASES[0]:
            missing_signers(capture)
        outcomes = [e for e in trace["events"] if e["phase"] == "D"]
        require(sorted(e["round"] for e in outcomes) == rounds, "missing decision rounds")
        require({e["signer"] for e in outcomes} == {2, 3, 4}, "missing local decision")
        print(f"{name}: {len(trace['events'])} events, decision rounds {rounds}", flush=True)
        yield trace, choices


def check_choices(groups):
    records = defaultdict(list)
    for choices in groups:
        for rule, rows in choices.items():
            records[rule].extend(rows)
    for rule, rows in sorted(records.items()):
        for i in range(0, len(rows), 100):
            batch = rows[i:i+100]
            expect(check(rule, batch), f"Rule {rule} from {i+1}", states=len(batch))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--model-only", action="store_true")
    mode.add_argument("--engine-only", action="store_true")
    mode.add_argument("--lean-only", action="store_true")
    mode.add_argument("--replay", type=Path, nargs="+", metavar="CHOICE_TRACE")
    parser.add_argument("--faulty", type=int, action="append", default=[],
                        help="zero-based Byzantine seat in every supplied trace")
    args = parser.parse_args()
    if args.faulty and not args.replay:
        parser.error("--faulty requires --replay")
    if not (args.replay or args.engine_only or args.lean_only):
        model()
    if args.model_only:
        return
    if args.replay:
        runs = [execution(p.read_text(encoding="utf-8"), args.faulty) for p in args.replay]
    else:
        runs = list(engines())
    traces, groups = zip(*runs)
    if not args.lean_only:
        check_choices(groups)
        for i in range(0, len(traces), 20):
            batch = traces[i:i+20]
            expect(replay(batch), f"Agreement from {i+1}", states=len(batch))
        if not args.replay:
            replay_faults(traces[0])
    if not args.engine_only:
        examples = [(t, True) for t in traces]
        if not args.replay:
            examples.extend((t, False) for t in proof_faults(*traces))
        prove(examples)


if __name__ == "__main__":
    main()
