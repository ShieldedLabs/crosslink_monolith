"""Connect each recorded human decision to the exact register they reviewed.

This checks Git ancestry, the register bytes and the named fingerprints.
It cannot verify identity, authority or the content of an external decision.
The CLI displays only reproducible coordinates and never grants approval.
"""
from __future__ import annotations

import argparse
from hashlib import sha256
import json
from pathlib import Path
import subprocess

from inventory.index import unique_keys
from .capture import REVISION, ROOT
from .core import check_digest

FOLDER = "pq-fat-pointer/verification/register"


def committed(project: Path, *args: str) -> bytes:
    try:
        return subprocess.check_output(["git", "--no-replace-objects", *args],
                                       cwd=project, stderr=subprocess.PIPE)
    except subprocess.CalledProcessError as exc:
        raise ValueError("Missing review files or unrelated revision. Check the full Git history") from exc


def release(revision: str, project: Path = ROOT) -> tuple[dict, str]:
    """A record must belong to this checkout's history and contain its source."""
    if not REVISION.fullmatch(revision):
        raise ValueError("Use the full review revision")
    if committed(project, "cat-file", "-t", revision) != b"commit\n":
        raise ValueError("The review revision must name a Git commit")
    committed(project, "merge-base", "--is-ancestor", revision, "HEAD")
    data = committed(project, "cat-file", "blob", f"{revision}:{FOLDER}/register.json")
    report = json.loads(data, object_pairs_hook=unique_keys)
    checked = report.get("checked", {})
    source = report.get("source", "")
    if (report.get("version") != 1 or not REVISION.fullmatch(source)
            or checked.get("revision") != source or checked.get("full") is not True
            or checked.get("fresh") != "Replay"):
        raise ValueError("Review requires the record of a full official replay")
    if committed(project, "cat-file", "-t", source) != b"commit\n":
        raise ValueError("The checked source must name a Git commit")
    committed(project, "merge-base", "--is-ancestor", source, revision)
    examples = committed(project, "cat-file", "blob", f"{revision}:{FOLDER}/examples.tsv")
    if checked.get("examplesDigest") != sha256(examples).hexdigest():
        raise ValueError("The examples and the reviewed register disagree")
    return report, sha256(data).hexdigest()


def coordinates(code: str, revision: str, anchor: tuple[dict, str]) -> dict[str, str]:
    report, digest = anchor
    packet = report.get("packets", {}).get(code)
    if not packet:
        raise ValueError(f"{code} is absent from the reviewed register")
    result = {"release": revision, "register": digest, "source": report["source"],
              "meaning": packet["meaningHash"], "evidence": packet["evidenceHash"]}
    for key in ("meaning", "evidence"):
        check_digest(result[key], code)
    return result


def verify(decisions: list[dict], project: Path = ROOT) -> None:
    cache = {}
    for entry in decisions:
        code, revision = entry["id"], entry["release"]
        if revision not in cache:
            cache[revision] = release(revision, project)
        expected = coordinates(code, revision, cache[revision])
        for key, value in expected.items():
            if entry.get(key) != value:
                raise ValueError(f"Recorded {key} differs from the reviewed register for {code}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("question", help="One question ID from the register")
    parser.add_argument("revision", help="Full Git commit of the review material")
    args = parser.parse_args()
    try:
        fields = coordinates(args.question, args.revision, release(args.revision))
    except ValueError as exc:
        parser.error(str(exc))
    for key, value in fields.items():
        print(f'{key} = "{value}"')


if __name__ == "__main__":
    main()
