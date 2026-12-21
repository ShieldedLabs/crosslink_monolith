"""Check the M2 export and report coverage of the bundled proof checkers.

Run in a trusted x86-64 Linux checkout. Exit 2 means incomplete coverage.
This command cannot change the official replay or grant a human review.
"""
from __future__ import annotations

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

from dashboard.inspect_lean import official
from dashboard.render import snapshot
from register.capture import sha

from .check import SOURCE

PIN = "ad830f725adace195ab9f34db7a5004f9cc5ad8179a5ff98a7eb7aba74e978b8"
ALLOWED = ["Classical.choice", "Quot.sound", "propext"]
CHECKS = ("leanchecker", "leanchecker-paranoid", "lean4lean", "nanoda_bin")
EXTRA = ("con-ron", "con-leche")
HEADER = "question\tnames\texport_sha256\tcon-ron\tcon-leche\n"


def export(env: dict, bin_dir: Path, dest: Path, roots: list[str]) -> None:
    if not roots or any(not re.fullmatch(r"[a-zA-Z_][a-zA-Z0-9_'.]*", n) for n in roots):
        raise ValueError("Invalid export selection")
    with dest.open("xb") as out:
        subprocess.run([bin_dir / "leanexport", "Replay", "--", *sorted(set(roots))],
                       stdout=out, env=env, cwd=dest.parent, check=True)


def inspect(source: Path, wanted: dict[str, str]) -> dict:
    """Check root presence and classification, independently of command status.

    This is an inventory of the pinned leanexport 3.1 stream. The actual
    judgments are made by the checkers, including on the proof bodies.
    """
    names, found, counts, axioms = {0: ""}, {}, Counter(), []
    with source.open("rb") as stream:
        meta = json.loads(next(stream))["meta"]
        if meta["format"]["version"] != "3.1.0":
            raise ValueError("Unexpected export format")
        for line in stream:
            item = json.loads(line)
            if "in" in item:
                part = item.get("str", item.get("num"))
                prefix = names[part["pre"]]
                end = str(part.get("str", part.get("i")))
                names[item["in"]] = prefix + "." + end if prefix else end
                continue
            if "ie" in item or "il" in item:
                continue
            (kind, value), = item.items()
            if kind == "inductive":
                block = [(k, x) for k, vs in value.items() for x in vs]
            else:
                block = [(kind, value)]
            for tag, obj in block:
                name = names[obj["name"]]
                if obj.get("isUnsafe") or obj.get("safety", "safe") != "safe":
                    raise ValueError("Unexpected unsafe declaration " + name)
                counts[tag] += 1
                if tag == "axiom":
                    axioms.append(name)
                if name in wanted:
                    if name in found:
                        raise ValueError("Repeated declaration " + name)
                    found[name] = {"thm": "theorem", "types": "inductive"}.get(tag, tag)
    if found != wanted or sorted(axioms) != ALLOWED:
        raise ValueError("Missing or changed named entry or unexpected axiom list")
    return {"format": meta, "roots": dict(Counter(found.values())), "records": dict(counts),
            "axioms": sorted(axioms), "sha256": sha(source)}


def command(tool: str, artifact: Path) -> list:
    if tool in ("leanchecker", "leanchecker-paranoid"):
        return ["--from-export", artifact]
    if tool == "lean4lean":
        return ["--import", artifact]
    if tool == "nanoda_bin":
        config = artifact.with_suffix(".nanoda.json")
        config.write_text(json.dumps(dict(use_stdin=False, export_file_path=str(artifact),
            permitted_axioms=ALLOWED, unpermitted_axiom_hard_error=True,
            num_threads=2, nat_extension=True, string_extension=True)))
        return [config]
    if tool not in EXTRA:
        raise ValueError("Unknown checker")
    return ["--verified", "--jobs=2", artifact]


def outcome(tool: str, code: int, text: str) -> str:
    if code == 0:
        return "accepted"
    m = re.search(r"fuel exhausted: (\w+) \[at ([^,\]]+)", text)
    if tool in EXTRA and code == 3 and m:
        return "fuel exhausted in " + m[1] + " at " + m[2]
    raise RuntimeError(f"{tool} exited {code}. Inspect the checker log.")


def run(env: dict, bin_dir: Path, tool: str, artifact: Path, log: Path) -> str:
    with log.open("xb") as out:
        result = subprocess.run([bin_dir / tool, *command(tool, artifact)],
                                env=env, cwd=artifact.parent, stdin=subprocess.DEVNULL,
                                stdout=out, stderr=subprocess.STDOUT, timeout=900)
    return outcome(tool, result.returncode, log.read_text())


def question(env: dict, bin_dir: Path, folder: Path, key: str, roots: list[str]) -> str:
    with tempfile.TemporaryDirectory(prefix="export-", dir=folder) as temp:
        artifact = Path(temp) / "question.ndjson"
        export(env, bin_dir, artifact, roots)
        digest = sha(artifact)
        results = [run(env, bin_dir, cmd, artifact, folder / f"{key}-{cmd}.log")
                   for cmd in EXTRA]
        if sha(artifact) != digest:
            raise ValueError("Input export changed")
    print(key, len(roots), *results, flush=True)
    return "\t".join([key, str(len(set(roots))), digest, *results]) + "\n"


def environment(report: dict, work: Path) -> tuple[Path, str, dict]:
    lean, version, env = official(report)
    paths = [str(work / "joint")] + [(work / k / "lean.path").read_text().strip()
                                    for k in ("formal", "rust")]
    env.update(LEAN_NUM_THREADS="2", LEAN_PATH=os.pathsep.join(paths),
               RAYON_NUM_THREADS="2", RUST_MIN_STACK="67108864")
    return lean, version, env


def both(row: str) -> bool:
    return row.rstrip("\n").split("\t")[3:] == ["accepted", "accepted"]


def isolate(env: dict, bin_dir: Path, dest: Path, pool: ThreadPoolExecutor,
            packets: dict, rows: list[str]) -> None:
    """Individually check roots outside successful packets, then their union."""
    codes = [line.split("\t", 1)[0] for line in rows]
    if codes != sorted(packets):
        raise ValueError("Missing or duplicate question")
    complete = {code for code, line in zip(codes, rows, strict=True) if both(line)}
    roots = {n for p in packets.values() for n in p["roots"]}
    covered = {n for code in complete for n in packets[code]["roots"]}
    folder = dest / "individual"
    folder.mkdir()
    checks = {n: pool.submit(question, env, bin_dir, folder, n, [n])
              for n in sorted(roots - covered)}
    lines = []
    for name, trial in checks.items():
        row = trial.result()
        lines.append(row)
        if both(row):
            covered.add(name)
    (dest / "individual.tsv").write_text(HEADER.replace("question", "declaration") + "".join(lines))
    if not covered:
        raise ValueError("No jointly accepted names")
    line = question(env, bin_dir, folder, "covered", sorted(covered))
    (dest / "combined.tsv").write_text(line)
    print("Names outside partial coverage", sorted(roots - covered))
    if not both(line):
        raise ValueError("Union of accepted names did not finish in both checkers")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("replay", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--jobs", type=int, choices=range(1, 5), default=2)
    parser.add_argument("--isolate", action="store_true",
                        help="Also check roots outside accepted packets and verify their union")
    args = parser.parse_args()
    work, dest = args.replay.resolve(strict=True), args.out.resolve()
    report, index, _, _ = snapshot(work)
    packets = report["packets"]
    if report["source"] != SOURCE or len(packets) != 58 or not report["checked"]["full"]:
        raise ValueError("Expected M2 proof inputs")
    lean, version, env = environment(report, work)
    print(version, flush=True)
    dest.mkdir(parents=True, exist_ok=False)
    artifact = dest / "review.ndjson"
    names = sorted({n for record in packets.values() for n in record["roots"]})
    export(env, lean.parent, artifact, names)
    if len(names) != 505 or sha(artifact) != PIN:
        raise ValueError("Unexpected root count or export checksum")
    inventory = inspect(artifact, {n: index[n]["kind"] for n in names})
    tools = CHECKS + EXTRA
    results = {}
    folder = dest / "questions"
    folder.mkdir()
    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        trials = {cmd: pool.submit(run, env, lean.parent, cmd, artifact, dest / (cmd + ".log"))
                  for cmd in tools}
        for cmd, trial in trials.items():
            results[cmd] = trial.result()
            print(cmd, results[cmd], flush=True)
        if sha(artifact) != PIN:
            raise ValueError("Full export changed")
        tests = [pool.submit(question, env, lean.parent, folder, key, v["roots"])
                 for key, v in sorted(packets.items())]
        rows = [trial.result() for trial in tests]
        if args.isolate:
            isolate(env, lean.parent, dest, pool, packets, rows)
    output = dest / "per-question.tsv"
    output.write_text(HEADER + "".join(rows))
    inventory.update(checkers=results, questions=sha(output))
    (dest / "coverage.json").write_text(json.dumps(inventory, sort_keys=True, indent=2) + "\n")
    builds = {cmd: sha(lean.parent / cmd) for cmd in ("leanexport", *tools)}
    (dest / "binaries.json").write_text(json.dumps(builds, sort_keys=True, indent=2) + "\n")
    print("Questions", len(rows), "report SHA-256", sha(output))
    if set(results.values()) != {"accepted"} or not all(map(both, rows)):
        print("Incomplete additional checker coverage. See coverage.json and per-question.tsv.")
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
