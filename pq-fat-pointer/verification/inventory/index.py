#!/usr/bin/env python3
"""Check the Lean declaration stream and hash full expressions, never display strings."""

from __future__ import annotations

import argparse
from collections import Counter
from hashlib import sha256
import json
from pathlib import Path
import sys
import tomllib
from typing import Iterable


def digest(tag: str, term: list) -> str:
    payload = json.dumps(["blincs-lean-v1", tag, term], ensure_ascii=False, separators=(",", ":"))
    return sha256(payload.encode("utf-8")).hexdigest()


def unique_keys(pairs: list[tuple]) -> dict:
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate key {key!r} in declaration stream")
        result[key] = value
    return result


def inventory(
    stream: Iterable[str], lakefile: Path | None = None, *,
    modules: Iterable[str] | None = None, include_terms: bool = False,
) -> list[dict]:
    """Hash one declaration at a time and require a complete, closed export."""
    records, counts = {}, None
    occurrences = Counter()
    for line in stream:
        if counts is not None:
            raise ValueError("extra input after the inventory trailer")
        row = json.loads(line, object_pairs_hook=unique_keys)
        if row.keys() == {"counts"}:
            counts = row["counts"]
            continue
        name = row["name"]
        if name in records:
            raise ValueError(f"duplicate declaration {name}")
        # Only shared equation and congruence helpers confirmed by Lean can
        # have multiple origins. Duplicate stream rows remain errors.
        owners = [row["module"]]
        origin = {"equationFor", "congruenceFor"} & row.keys()
        if "alsoIn" in row or origin:
            parent, _, suffix = name.rpartition(".")
            extra = row.get("alsoIn")
            field = "congruenceFor" if suffix == "congr_simp" else "equationFor"
            if (not isinstance(extra, list) or not extra or origin != {field}
                    or row[field] != parent or parent not in row["typeDeps"] or row["kind"] != "theorem"
                    or row["line"] is not None or row["endLine"] is not None
                    or not (suffix in ("eq_def", "congr_simp")
                            or (suffix.startswith("eq_") and suffix[3:].isdigit()))):
                raise ValueError(f"invalid shared helper {name}")
            owners.extend(extra)
            if owners != sorted(set(owners)):
                raise ValueError(f"invalid module attribution for {name}")
        occurrences.update(owners)
        key, proof = row.pop("key"), row.pop("proof")
        if key[1] != row["kind"] or (proof is not None) != (row["kind"] == "theorem"):
            raise ValueError(f"unexpected proof or declaration kind for {name}")
        if include_terms:
            row["kernel"] = key
        row["sha256"] = digest("statement", key)
        row["proofSha256"] = digest("proof", proof) if proof is not None else None
        for field in ("typeDeps", "valueDeps", "proofDeps", "axioms"):
            if len(set(row[field])) != len(row[field]):
                raise ValueError(f"ambiguous {field} display names in {name}")
            row[field].sort()
        records[name] = row

    if not counts or counts != dict(occurrences):
        raise ValueError("incomplete or mismatched declaration export")
    if lakefile is not None:
        config = tomllib.loads(lakefile.read_text(encoding="utf-8"))
        expected = sorted(config["defaultTargets"])
        libraries = sorted(lib["name"] for lib in config["lean_lib"])
        if expected != sorted(counts) or expected != libraries:
            raise ValueError("exported modules do not match Lake libraries and targets")
    if modules is not None and sorted(modules) != sorted(counts):
        raise ValueError("exported modules do not match the requested module names")
    for name, row in records.items():
        deps = set(row["typeDeps"] + row["valueDeps"] + row["proofDeps"])
        external = row["external"]
        if deps.difference(records) != set(external) or counts.keys() & external.values():
            raise ValueError(f"incomplete or ambiguous dependencies for {name}")
    return [records[name] for name in sorted(records)]


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lakefile", type=Path, help="require exactly this project's proof modules")
    parser.add_argument("--modules", nargs="+", help="require this exact module list")
    parser.add_argument(
        "--include-terms", action="store_true",
        help="include each complete fingerprint input as a compact term graph",
    )
    args = parser.parse_args()
    try:
        records = inventory(
            sys.stdin, args.lakefile, modules=args.modules, include_terms=args.include_terms,
        )
    except (TypeError, KeyError, ValueError, IndexError) as error:
        sys.exit(f"invalid declaration inventory: {error}")
    json.dump(records, sys.stdout, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    print()


if __name__ == "__main__":
    main()
