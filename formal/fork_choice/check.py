"""Check one finite fork choice configuration and retain TLC's output in the run directory."""

from pathlib import Path
import re
import shutil
import subprocess
import sys


def observations(dump):
    """Read the three state fields of the small, string-valued TLC 2.19 state dump."""
    for state in re.split(r"^State \d+:\s*$", dump, flags=re.M)[1:]:
        fields = dict(re.findall(r'^/\\ (\w+) = (.+)$', state, re.M))
        seen = frozenset(re.findall(r'"(\w+)"', fields["seen"]))
        yield seen, fields["best"].strip('"'), fields["fin"].strip('"')


def check_coverage(dump, short_limit):
    states = set(observations(dump))
    # Same blocks, different arrival orders. An earlier E can finalize B
    # before Z arrives. Replacing E needs a three-block reorg down to B.
    # Seeing Z first leaves fin at A under either depth limit.
    for seen, best, fin in [
        ("GABCDEXYZ", "E" if short_limit else "Z", "B"),
        ("GABCDEXYZ", "Z", "A"),
        ("GABCDEUVW", "E", "B"),  # W has more work but diverges below B.
        ("GABCRS", "C" if short_limit else "S", "G"),
    ]:
        if (frozenset(seen), best, fin) not in states:
            raise ValueError(f"Missing witness: seen={seen} best={best} fin={fin}")
    print(f"Coverage witnesses present among {len(states)} distinct states.")


def string_states(dump):
    """Read only string-valued fields from the TLC dump."""
    return [dict(re.findall(r'^/\\ (\w+) = "([^"]+)"$', state, re.M))
            for state in re.split(r"^State \d+:\s*$", dump, flags=re.M)[1:]]


def storage_coverage(states):
    for marker in ("A", "B"):
        for event in ("Failed", "Write", "Cache", "Notify", "Load"):
            if not any(s["event"] == event and s["marker"] == marker for s in states):
                raise ValueError(f"Missing L2 witness: {event} {marker}")
    print("Both advances, failures, publications and restores are reachable.")


def activation_coverage(dump):
    states = set()
    for state in re.split(r"^State \d+:\s*$", dump, flags=re.M)[1:]:
        fields = dict(re.findall(r'^/\\ (\w+) = (.+)$', state, re.M))
        chain = "".join(re.findall(r'"(\w+)"', fields["chain"]))
        states.add((chain, fields["fin"].strip('"')))
    for witness in [("GAB", "-"), ("GABC", "A"), ("GABD", "A"),
                    ("GABDF", "A"), ("GXYZ", "X")]:
        if witness not in states:
            raise ValueError(f"Missing L3 witness: {witness}")
    print("Both activation histories, replacement at h2 and extension are reachable.")


def snapshot_coverage(states):
    reached = {(s["event"], s["newest"]) for s in states}
    for kind in ("Applied", "Restored", "Dropped"):
        for tfc in (("Genesis", "Right") if kind == "Dropped" else
                    ("Genesis", "Repeat", "Left", "Right")):
            if (kind, tfc) not in reached:
                raise ValueError(f"Missing B1 witness: {kind} {tfc}")
    print("Reached both histories, normal replay and replay after dropping BFT.")


def decision_coverage(states):
    for snapshot in ("A1", "B1"):
        for marker in ("-", "G"):
            if not any(s["event"] == "Decided" and s["snapshot"] == snapshot
                       and s["oldFin"] == marker for s in states):
                raise ValueError(f"Missing decision witness: {snapshot} with fin {marker}")
    if not any(s["event"] == "Admitted" and s["best"] == "B3" and s["fin"] == "B1"
               for s in states):
        raise ValueError("Missing subsequent winning admission")
    print("Decisions on both branches, unset and set markers, and later branch switch reached.")


def participation_coverage(states):
    reached = {(s["phase"], s["fin"]) for s in states}
    for phase, marker in (("Boundary", "H"), ("Switch", "B"), ("Drop", "G"),
                          ("Wait", "G"), ("Fetched", "G"), ("Need", "G"),
                          ("Conflict", "G"), ("Restart", "H"), ("Mine", "G")):
        if (phase, marker) not in reached:
            raise ValueError(f"Missing BFT witness: {phase} with fin {marker}")
    print("Reached the exact limit, a switch, both stops, restart and continued mining.")


def check(config):
    modules = {"L2": "FinStorage.tla", "L3": "Activation.tla", "Decision": "Decisions.tla",
               "B1": "Snapshots.tla"}
    participation = ("B3", "B4")
    modules["R1"] = "Reorg.tla"
    modules["B2"] = "PrefixStep.tla"
    modules.update(dict.fromkeys(participation, "Participation.tla"))
    rule = next((r for r in (*modules, "F2", "L1") if config.startswith(r)), "F1")
    module = modules.get(rule, "ForkChoice.tla")
    result = subprocess.run(
        [shutil.which("tlc") or "tlc", "-workers", "1", "-dump", config, "-config", config + ".cfg",
         module],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=120,
    )
    print(result.stdout)
    case = config.removeprefix(rule)
    if case in ("Offer", "Citation", "Marker", "Sibling", "Beyond", "Evict", "Bond", "Aggregate", "SkipFetch",
                "Premature", "StopWaiting", "LateSign", "LateSend", "Continue", "Task", "LostRecord", "Resume", "Thaw",
                "HeightOnly", "SideChain", "TieSwitch", "FreezeBest", "FreezeFin",
                "Early", "Async", "IgnoreError", "WrongHash", "Forget",
                "WaitForTFC", "WrongBranch", "Reset", "Switch", "Finalize", "Clear",
                "OldSnapshot", "BestSibling", "Header", "StaleTip", "StaleWatch"):
        # TLC 2.19 exit 12 is an invariant violation. A parser error or a
        # different failing invariant must never count as a successful control.
        # PrefixStep enumerates complete transitions as initial states.
        suffix = " by the initial state:" if rule == "B2" else "."
        return result.returncode == 12 and f"Invariant {rule} is violated{suffix}" in result.stdout
    if result.returncode or "Model checking completed. No error has been found." not in result.stdout:
        return False
    dump = Path(config + ".dump").read_text()
    readers = {"L2": storage_coverage, "Decision": decision_coverage, "B1": snapshot_coverage}
    if rule == "B2":
        steps = {(s["before"], s["cited"], s["fin"]) for s in string_states(dump)}
        for step in [("G", "X", "X"), ("G", "Y", "H"), ("H", "G", "H"), ("H", "B", "H")]:
            if step not in steps:
                raise ValueError(f"Missing B2 induction step: {step}")
    elif rule == "R1":
        reached = {(s["phase"], s["cited"], s["fin"], s["offered"]) for s in string_states(dump)}
        for step in [("Before", "-", "G", "X"), ("Away", "-", "G", "-"),
                     ("Away", "H", "H", "-"), ("Back", "-", "G", "Q"), ("Back", "A", "A", "Q")]:
            if step not in reached:
                raise ValueError(f"Missing R1 witness: {step}")
    elif rule in participation:
        participation_coverage(string_states(dump))
    elif rule in readers:
        readers[rule](string_states(dump))
    elif rule == "L3":
        activation_coverage(dump)
    else:
        check_coverage(dump, case == "ShortLimit")
    return True


if __name__ == "__main__":
    sys.exit(0 if check(sys.argv[1]) else 1)
