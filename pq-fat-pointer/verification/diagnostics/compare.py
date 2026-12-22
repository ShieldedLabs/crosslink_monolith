"""Compare an isolated proof-only experiment to the pinned M2 review surface.

This does not create a release receipt. Run only on trusted workspaces.
"""
from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import subprocess

from dashboard.inspect_lean import commands, check_axioms
from dashboard.render import snapshot
from register import build, capture, core

from . import kernels as k, rewrite

TARGET = "ApplicationTrace.identity_eval"
RETRY = ("ENC-03", "HASH-04", "HASH-08")


def inspect_surface(work: Path, report: dict, index: dict, dest: Path) -> bytes:
    """Print only types of theorems, full definitions and all axiom lists."""
    lean, _, env = k.environment(report, work)
    packets = report["packets"]
    source = commands(report, index, sorted(packets))
    output = subprocess.check_output([lean, "-t0", "--stdin"], input=source,
                                     env=env, cwd=work / "joint", text=True)
    check_axioms(output, index, {n for p in packets.values() for n in p["roots"]})
    dest.write_text(output)
    return dest.read_bytes()


def cross(work: Path, report: dict, index: dict, dest: Path, jobs: int) -> dict:
    lean, version, env = k.environment(report, work)
    packets = report["packets"]
    names = {n for p in packets.values() for n in p["roots"]}
    if report["source"] != k.SOURCE or len(names) != 505 or len(packets) != 58:
        raise ValueError("Expected M2 review inputs")
    print(version, flush=True)
    artifact = dest / "alternate.ndjson"
    k.export(env, lean.parent, artifact, sorted(names))
    data = k.inspect(artifact, {name: index[name]["kind"] for name in names})
    if data["sha256"] == k.PIN:
        raise ValueError("The export must differ from the original")
    tools = k.CHECKS + k.EXTRA
    data["binaries"] = {cmd: capture.sha(lean.parent / cmd) for cmd in ("leanexport", *tools)}
    data["checkers"] = {}
    with ThreadPoolExecutor(max_workers=jobs) as pool:
        checks = {cmd: pool.submit(k.run, env, lean.parent, cmd, artifact, dest / (cmd + ".log"))
                  for cmd in tools}
        for cmd, trial in checks.items():
            data["checkers"][cmd] = trial.result()
            print(cmd, data["checkers"][cmd], flush=True)
        if capture.sha(artifact) != data["sha256"]:
            raise ValueError("The alternate export changed")
        repeats = [pool.submit(k.question, env, lean.parent, dest, code, packets[code]["roots"])
                   for code in RETRY]
        rows = [trial.result() for trial in repeats]
    retry = dest / "retry.tsv"
    retry.write_text(k.HEADER + "".join(rows))
    data["retry"] = capture.sha(retry)
    if set(data["checkers"].values()) != {"accepted"} or not all(map(k.both, rows)):
        raise ValueError("Incomplete coverage. Inspect the checker logs.")
    return data


def inputs(ref: Path, work: Path, report: dict) -> dict:
    """Check source snapshots, regenerated model and disclosed fixtures only."""
    for sub in ("formal", "rust", "joint"):
        def selection(base: Path) -> set[Path]:
            root = base / sub
            return {p.relative_to(root) for part in (root, root / "Pilot")
                    for p in part.glob("*.lean")} | {
                Path(f) for f in ("lakefile.toml", "lake-manifest.json", "lean-toolchain")
                if (root / f).exists()}

        paths = selection(ref)
        if paths != selection(work):
            raise ValueError("Source file set changed in " + sub)
        for path in paths:
            old = (ref / sub / path).read_bytes()
            if sub == "formal" and path == Path(rewrite.FILE):
                old = rewrite.replace(old, rewrite.TEMPLATE.read_bytes())
            if old != (work / sub / path).read_bytes():
                raise ValueError("Unexpected change to " + str(path))
    records = {}
    for file in ("rust/extraction.json", "joint.log", "replay.log", "application.log",
                 "vote.tsv", "rosters.json"):
        capture.check_copy(ref / file, work / file)
        records[file] = capture.sha(work / file)
    for group, key in (("formal", "formal"), ("rust", "pilot")):
        lines = (work / (group + ".log")).read_text().splitlines()
        for name in report["checked"][key]["modules"]:
            if lines.count("replaying " + name) != 1:
                raise ValueError("Missing or duplicate replay of " + name)
        if group == "formal":
            for test in capture.AGREEMENT:
                if lines.count(f"test {test} ... ok") != 1:
                    raise ValueError("Missing or duplicate Rust comparison " + test)
        elif "Passed the Rust roster extraction, official Lean build, axiom audit and replay." not in lines:
            raise ValueError("Missing Rust extraction replay")
    return records


def named(old: dict, new: dict, roots: set[str]) -> list[str]:
    altered = []
    for name in sorted(roots):
        for field in ("kind", "module", "private", "sha256", "kernel", "axioms"):
            if old[name][field] != new[name][field]:
                raise ValueError("Changed " + field + " of " + name)
        if old[name]["proofSha256"] != new[name]["proofSha256"]:
            altered.append(name)
    if altered != [TARGET]:
        raise ValueError("Unexpected changed public proofs " + repr(altered))
    return altered


def meaning(report: dict, old: dict, new: dict) -> dict:
    """Recompute meaning only. Never attach the release receipt to a new proof."""
    base = capture.read(capture.V / "baseline.toml")
    specs = capture.read(capture.REGISTER / "packets.toml")
    packets = report["packets"]
    roots = {n for record in packets.values() for n in record["roots"]}
    if packets.keys() != specs["packet"].keys() or len(roots) != 505 or len(packets) != 58:
        raise ValueError("Different review surface")
    helper = "_private.ApplicationTrace.0.ApplicationTrace.identity_eval._simp_1_1"
    if new.keys() - old.keys() != {helper} or old.keys() - new.keys():
        raise ValueError("Expected a single additional helper")
    if not new[helper]["private"] or new[helper]["kind"] != "theorem":
        raise ValueError("The extra declaration must be a private theorem")
    if TARGET not in roots:
        raise ValueError("Missing public theorem")
    changed = named(old, new, set(old))
    proofs = []
    meanings = {}
    for code, item in sorted(packets.items()):
        spec = specs["packet"][code]
        for idx in (old, new):
            build.validate_packet(idx, code, spec, specs["trust"])
            used = core.closure(idx, spec["roots"], proofs=True)
            roles = {report["modules"][m]["role"] for x in used
                     for m in [idx[x]["module"], *idx[x].get("alsoIn", [])]}
            if roles & {"historical", "adapt"}:
                raise ValueError("Excluded module in " + code)
            premises = build.meaning_inputs(code, spec, specs["trust"], base,
                                            report["checked"], "extraction" in roles)
            if core.semantic_fingerprint(idx, spec["roots"], premises) != item["meaningHash"]:
                raise ValueError("Changed meaning of " + code)
        meanings[code] = item["meaningHash"]
        if core.terms(old, spec["roots"], proofs=True) != core.terms(new, spec["roots"], proofs=True):
            proofs.append(code)
    if proofs != list(RETRY):
        raise ValueError("Unexpected proof dependencies " + repr(proofs))
    return {"identicalNamedStatements": len(roots), "changedNamedProofs": changed,
            "identicalMeanings": len(meanings), "changedProofClosures": proofs,
            "meaningDigests": core.digest("supplement-meanings", meanings),
            "originalDeclarations": len(old), "alternateDeclarations": len(new),
            "addedDeclarations": sorted(new.keys() - old.keys()),
            "removedDeclarations": sorted(old.keys() - new.keys())}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("original", type=Path)
    parser.add_argument("alternate", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--jobs", type=int, choices=range(1, 5), default=2)
    args = parser.parse_args()
    ref, work = (p.resolve(strict=True) for p in (args.original, args.alternate))
    dest = args.out.resolve()
    report, old, _, _ = snapshot(ref)
    files = inputs(ref, work, report)
    new = build.load_inventory(work / "inventory.json")
    summary = meaning(report, old, new)
    print("Identical question meanings", summary["identicalMeanings"], flush=True)
    dest.mkdir(parents=True, exist_ok=False)
    original = inspect_surface(ref, report, old, dest / "reference.txt")
    alternate = inspect_surface(work, report, new, dest / "alternative.txt")
    if original != alternate:
        raise ValueError("Lean displays or axioms changed")
    data = cross(work, report, new, dest, args.jobs)
    data.update(originalSource=rewrite.ORIGINAL, alternateSource=rewrite.ALTERNATE,
                comparison=summary, identicalChecks=files,
                surface=capture.sha(dest / "reference.txt"))
    (dest / "alternate.json").write_text(json.dumps(data, sort_keys=True, indent=2) + "\n")
    print("The alternative passed all six checks. No release or review record changed.")


if __name__ == "__main__":
    main()
