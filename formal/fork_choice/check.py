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


def storage_coverage(dump):
    states = [dict(re.findall(r'^/\\ (\w+) = "([^"]+)"$', state, re.M))
              for state in re.split(r"^State \d+:\s*$", dump, flags=re.M)[1:]]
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


def check(config):
    rule = config[:2] if config.startswith(("F2", "L1", "L2", "L3")) else "F1"
    module = {"L2": "FinStorage.tla", "L3": "Activation.tla"}.get(rule, "ForkChoice.tla")
    result = subprocess.run(
        [shutil.which("tlc") or "tlc", "-workers", "1", "-dump", config, "-config", config + ".cfg",
         module],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=120,
    )
    print(result.stdout)
    case = config.removeprefix(rule)
    if case in ("HeightOnly", "SideChain", "TieSwitch", "FreezeBest", "FreezeFin",
                "Early", "Async", "IgnoreError", "WrongHash", "Forget",
                "WaitForTFC", "WrongBranch", "Reset"):
        # TLC 2.19 exit 12 is an invariant violation. A parser error or a
        # different failing invariant must never count as a successful control.
        return result.returncode == 12 and f"Invariant {rule} is violated." in result.stdout
    if result.returncode or "Model checking completed. No error has been found." not in result.stdout:
        return False
    dump = Path(config + ".dump").read_text()
    if rule == "L2":
        storage_coverage(dump)
    elif rule == "L3":
        activation_coverage(dump)
    else:
        check_coverage(dump, case == "ShortLimit")
    return True


if __name__ == "__main__":
    sys.exit(0 if check(sys.argv[1]) else 1)
