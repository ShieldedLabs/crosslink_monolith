"""Check PK2 and PK4 contextual hot-key publication with certificate validity supplied."""

import argparse
from pathlib import Path
import re
import subprocess
import sys

HERE = Path(__file__).resolve().parent
SPEC = HERE.parent / "spec/HotKey.tla"
sys.path.insert(0, str(HERE.parent))
from checks import ROOT, cargo, expect, tla, tlc
sys.path.insert(0, str(ROOT / "formal/tools"))
from verify import rust_tests_passed

TEST_PREFIX = "service::check::bond::tests::"
TEST_NAMES = tuple(TEST_PREFIX + name for name in (
    "a_hot_key_certificate_needs_stake_in_its_identity",
    "a_hot_key_certificate_sees_the_stake_of_earlier_actions_in_its_block",
    "a_hot_key_version_the_chain_does_not_hold_is_read_from_the_finalized_state",
))

# Effective state after prior accepted actions, prescribed independently of
# admission implementation. None represents no prior publication.
CASES = {
    "no-stake": (None, 0, False, False),
    "wrong-target": (None, 0, False, False),
    "unbonding": (None, 0, False, False),
    "zero-bank": (None, 0, False, False),
    "active-bond": (None, 0, True, False),
    "positive-bank": (None, 0, False, True),
    "finalized-lower": (2, 1, True, False),
    "finalized-equal": (2, 2, True, False),
    "finalized-higher": (2, 3, True, False),
    "earlier-version-lower": (3, 2, True, False),
    "earlier-version-equal": (3, 3, True, False),
    "earlier-version-next": (3, 4, True, False),
    "before-create": (None, 0, False, False),
    "after-create": (None, 0, True, False),
    "after-unbond": (None, 0, False, False),
    "after-redelegate-away": (None, 0, False, False),
    "after-full-conversion-redelegate": (0, 1, False, False),
    "after-partial-conversion-redelegate": (0, 1, False, True),
}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def optional_version(text):
    require(text == "-" or re.fullmatch(r"0|[1-9][0-9]*", text), "invalid version")
    return [] if text == "-" else [int(text)]


def project(log):
    rows = []
    seen = set()
    for line in log.splitlines():
        if not line.startswith("HotKeyContext "):
            continue
        words = line.split()
        require(len(words) == 8, "wrong hot-key context record shape")
        _, label, old, new, active, bank, accepted, installed = words
        require(label in CASES and label not in seen, "unknown or duplicate hot-key context case")
        seen.add(label)
        require(all(v in ("0", "1") for v in (active, bank, accepted)), "invalid boolean")
        before, after = optional_version(old), optional_version(installed)
        require(re.fullmatch(r"0|[1-9][0-9]*", new), "invalid proposed version")
        actual = (before[0] if before else None, int(new), active == "1", bank == "1")
        require(actual == CASES[label], "wrong contextual state for " + label)
        rows.append(dict(before=before, proposed=int(new), active=active == "1",
                         bank=bank == "1", accepted=accepted == "1", after=after))
    require(seen == set(CASES), "missing contextual hot-key cases")
    print(f"contextual hot-key manifest: {len(rows)} distinct cases")
    return rows


def replay(rows):
    return tlc(HERE / "traces/HotKeyReplay.tla", HERE / "traces/HotKeyReplay.cfg", SPEC,
               records=[tla(row) for row in rows])


def controls(rows):
    rejected = next(row for row in rows if not row["accepted"])
    accepted = next(row for row in rows if row["accepted"])
    stale = next(row for row in rows if row["before"] and row["proposed"] < row["before"][0])
    for label, row in (("admit ineligible identity", dict(rejected, accepted=True, after=[rejected["proposed"]])),
                       ("refuse eligible identity", dict(accepted, accepted=False, after=accepted["before"])),
                       ("admit stale version", dict(stale, accepted=True, after=[stale["proposed"]])),
                       ("change state on refusal", dict(rejected, after=[rejected["proposed"]]))):
        expect(replay([row]), label, violation="ObservedHotKeyContext")



def reader_controls():
    lines = []
    for label, (old, new, active, bank) in CASES.items():
        accepted = (old is None or new > old) and (active or bank)
        installed = new if accepted else old
        old_text = "-" if old is None else str(old)
        installed_text = "-" if installed is None else str(installed)
        lines.append(f"HotKeyContext {label} {old_text} {new} {int(active)} {int(bank)} {int(accepted)} {installed_text}\n")
    text = "".join(lines)
    rows = project(text)
    for label, changed in (("missing contextual row", "".join(lines[1:])),
                           ("duplicated contextual row", text + lines[0]),
                           ("wrong input category", text.replace("finalized-lower 2 1", "finalized-lower 2 3", 1))):
        try:
            project(changed)
        except ValueError:
            print(label + ": detected")
        else:
            raise ValueError("accepted " + label)
    controls(rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--models", "--model-only", action="store_true")
    parser.add_argument("--node", "--node-only", action="store_true")
    parser.add_argument("--controls-only", action="store_true")
    parser.add_argument("--replay", type=Path)
    args = parser.parse_args()
    if args.controls_only:
        reader_controls()
    if args.models:
        expect(tlc(HERE / "models/HotKeyCases.tla", HERE / "models/HotKeyCases.cfg", SPEC),
               "contextual hot-key publication", states=100)
    if args.node:
        result = subprocess.run(cargo("test", "-p", "zebra-state", "--lib", TEST_PREFIX + "a_hot_key_", "--",
                                      "--show-output", "--test-threads=1"), cwd=ROOT / "zebra-crosslink",
                                text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=1200)
        print(result.stdout, end="", flush=True)
        require(result.returncode == 0, "contextual Rust tests failed")
        log = result.stdout
    elif args.replay:
        log = args.replay.read_text()
    else:
        return
    require(rust_tests_passed(log, TEST_NAMES, allow_selection=True), "Rust test completion missing")
    rows = project(log)
    expect(replay(rows), "observed contextual hot-key publication", states=len(rows))
    controls(rows)


if __name__ == "__main__":
    main()
