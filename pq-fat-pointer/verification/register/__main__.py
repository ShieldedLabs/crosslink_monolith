"""Check or generate the BLINCS register using an official replay directory.

Use --write only to refresh generated artifacts. No command grants a human
review or changes the independent decision history.
"""
from __future__ import annotations

import argparse
from collections import Counter
from difflib import unified_diff
import json
from pathlib import Path
import sys

from . import examples
from .build import load_inventory, make
from .capture import REGISTER, ROOT, git, receipt


def serialized(report: dict) -> str:
    return json.dumps(report, ensure_ascii=False, indent=2, sort_keys=True) + "\n"


def delta(previous: dict, new: dict) -> list[str]:
    """Explain why a review/build lock needs attention."""
    changes = []
    for key in ("modules", "packets"):
        old, now = previous[key], new[key]
        for name in sorted(old.keys() - now.keys()):
            changes.append(f"removed {key[:-1]} {name}")
        for name in sorted(now.keys() - old.keys()):
            changes.append(f"added {key[:-1]} {name}")
        for name in sorted(now.keys() & old.keys()):
            if old[name] == now[name]:
                continue
            if key == "modules":
                label = "declarations" if old[name]["names"] != now[name]["names"] else "content"
            elif old[name]["meaningHash"] != now[name]["meaningHash"]:
                label = "meaning or assumptions"
            elif old[name]["evidenceHash"] != now[name]["evidenceHash"]:
                label = "build evidence"
            else:
                label = "review history"
            changes.append(f"{name} changed {label}")
    if previous["checked"] != new["checked"]:
        changes.append("replay evidence changed")
    return changes


def preserve_history(previous: dict, report: dict) -> None:
    """Refreshing a checked snapshot must never erase an audit decision."""
    people = {person["id"]: person for person in report.get("people", [])}
    for person in previous.get("people", []):
        current = people.get(person["id"])
        if (not current or any(current[k] != person[k] for k in ("name", "appointment"))
                or set(person["packets"]) - set(current["packets"])):
            raise ValueError("An existing reviewer assignment was changed or removed")
    for code, old in previous["packets"].items():
        history = old["history"]
        if not history:
            continue
        if (code not in report["packets"] or
                report["packets"][code]["history"][:len(history)] != history):
            raise ValueError("Review history is append-only for " + code)


def compare_committed_history(report: dict) -> None:
    """Also protect the committed records if local generated files are deleted."""
    path = (REGISTER / "register.json").relative_to(ROOT)
    tree_path = git(ROOT, "ls-tree", "--name-only", "--full-name", "HEAD", "--", str(path))
    if tree_path:
        previous = json.loads(git(ROOT, "show", "HEAD:" + tree_path))
        preserve_history(previous, report)


def check(report: dict, api: str, directory: Path) -> None:
    lock, surface = directory / "register.json", directory / "surface.tsv"
    if not (lock.exists() and surface.exists()):
        raise ValueError("The register snapshot or public surface list is absent")
    if api != surface.read_text():
        diff = unified_diff(surface.read_text().splitlines(), api.splitlines(),
                            "registered", "current", lineterm="", n=1)
        raise ValueError("Public review surface changed\n" + "\n".join(list(diff)[:60]))
    if serialized(report) != lock.read_text():
        changes = delta(json.loads(lock.read_text()), report)
        raise ValueError("Register is out of date\n" + "\n".join(changes))


def write(report: dict, api: str, directory: Path) -> None:
    if not report["checked"]["full"]:
        raise ValueError("Full signed fixtures are required for a public snapshot")
    lock = directory / "register.json"
    if lock.exists():
        previous = json.loads(lock.read_text())
        preserve_history(previous, report)
        for change in delta(previous, report):
            print(change)
    lock.write_text(serialized(report))
    (directory / "surface.tsv").write_text(api)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("build", type=Path, help="Fresh verification/check.sh work directory")
    parser.add_argument("--source", help="Exact revision of the checked code, defaults to the published pin")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--write", action="store_true", help="Refresh generated evidence and source links")
    mode.add_argument("--preview", action="store_true", help="Run checks without the full fixture or lock")
    args = parser.parse_args()
    previous = REGISTER / "register.json"
    if args.source:
        revision = args.source
    elif args.write or args.preview:
        revision = git(ROOT, "rev-parse", "HEAD")
    else:
        revision = json.loads(previous.read_text())["source"]
    build = args.build.resolve()
    index = load_inventory(build / "inventory.json")
    checked = receipt(build, index, revision, full=not args.preview)
    report, _, api = make(index, checked)
    compare_committed_history(report)
    records = examples.collect(build, full=not args.preview)
    examples.confirm(records, checked["examplesDigest"])
    public = REGISTER / examples.FILE
    if args.write:
        write(report, api, REGISTER)
        public.write_bytes(records)
    elif not args.preview:
        check(report, api, REGISTER)
    if not args.preview and public.read_bytes() != records:
        raise ValueError("Per-case examples differ from the checked files")
    print(f"Checked {len(index):,} distinct declarations in {len(report['modules'])} modules.")
    summary = Counter(x["human"] for x in report["packets"].values())
    print(f"Human review of {len(report['packets'])} packets. " +
          ", ".join(f"{n} {label}" for label, n in sorted(summary.items())) + ".")
    if args.preview:
        print("Preview only. The publication lock and full signed fixtures were omitted.")


if __name__ == "__main__":
    try:
        main()
    except (KeyError, OSError, ValueError, TypeError) as exc:
        sys.exit(f"Register check failed. {exc}")
