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


def check(config):
    result = subprocess.run(
        [shutil.which("tlc") or "tlc", "-workers", "1", "-dump", config, "-config", config + ".cfg",
         "ForkChoice.tla"],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=120,
    )
    print(result.stdout)
    rule = config[:2] if config.startswith(("F2", "L1")) else "F1"
    case = config.removeprefix(rule)
    if case in ("HeightOnly", "SideChain", "TieSwitch", "FreezeBest", "FreezeFin"):
        # TLC 2.19 exit 12 is an invariant violation. A parser error or a
        # different failing invariant must never count as a successful control.
        return result.returncode == 12 and f"Invariant {rule} is violated." in result.stdout
    if result.returncode or "Model checking completed. No error has been found." not in result.stdout:
        return False
    check_coverage(Path(config + ".dump").read_text(), case == "ShortLimit")
    return True


if __name__ == "__main__":
    sys.exit(0 if check(sys.argv[1]) else 1)
