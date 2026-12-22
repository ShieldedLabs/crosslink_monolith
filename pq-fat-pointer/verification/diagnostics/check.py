"""Optional all-size check of the roster reader, using an existing full replay.

Run from pq-fat-pointer/verification in a trusted checkout.
"""
from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from check_admission import check_regions, corpus
from dashboard.inspect_lean import check_axioms, official
from dashboard.render import snapshot
from register import examples
from register.capture import V, sha

from .derive import HERE, derive

SOURCE = "6ee83424e04b1c1b21c49df4dc69bba0253d8bb9"
EXTRA = {f"{kind} {n}" for kind in ("all", "sparse", "threshold") for n in (63, 64, 65)}
LARGE = {f"{kind} {n}" for kind in ("all", "sparse", "threshold") for n in (1023, 1024)}
LARGE.add("signed fixture")
ROOTS = ("cached_eq", "prefix_eq", "admission_eq", "offset_eq", "regions_eq")


def native(work: Path, out: Path, env: dict) -> None:
    """Re-extract the Rust model and use the CLI built under the pinned profile."""
    evidence = out / "extraction.json"
    with (out / "extraction.log").open("x") as log:
        subprocess.run([V / "rust/extract.sh", "--check", "--evidence", evidence],
                       cwd=V / "rust", env=env, stdout=log, stderr=subprocess.STDOUT, check=True)
    if evidence.read_bytes() != (work / "rust/extraction.json").read_bytes():
        raise ValueError("Extraction differs from the original replay")
    shutil.copy2(V / "rust/target/release/examples/roster", out / "roster")
    print("Regenerated Rust extraction matches the full replay.", flush=True)
    print("Local Rust example SHA-256", sha(out / "roster"), flush=True)


def compile_view(out: Path, lean: Path, env: dict) -> None:
    for module in ("LookupView", "ViewAudit"):
        log = subprocess.check_output([lean, "-t0", "-o", module + ".olean", module + ".lean"],
                                      cwd=out, env=env, text=True)
        (out / (module + ".log")).write_text(log)
    if log != (HERE / "declarations.txt").read_text():
        raise ValueError("Diagnostic declarations changed. Inspect ViewAudit.log")
    expected = {"LookupView." + root: {"axioms": ["propext", "Quot.sound"] +
                ([] if root == "cached_eq" else ["Classical.choice"])} for root in ROOTS}
    check_axioms(log, expected, set(expected))
    print(log, end="", flush=True)


def replay(out: Path, lean: Path, env: dict) -> None:
    with (out / "replay.log").open("x") as log:
        subprocess.run([lean.with_name("leanchecker"), "--fresh", "-v", "ViewAudit"],
                       env=env, cwd=out, stdout=log, stderr=subprocess.STDOUT, check=True)
    if (out / "replay.log").read_text().strip() != "replaying ViewAudit with --fresh":
        raise ValueError("Unexpected fresh replay report. Inspect replay.log")
    print("Fresh official kernel replay passed for ViewAudit and its imports.", flush=True)


def match_inputs(cases: list, rows: list) -> None:
    """Require exactly the original, ordered corpus, including both input digests."""
    if len(rows) != 328 or len({row[1] for row in rows}) != 328:
        raise ValueError("Incomplete roster corpus")
    for (name, st, proof, used), row in zip(cases, rows, strict=True):
        want = "reject" if used is None else str(used)
        if examples.describe("admission", name, st, proof, want) != row[:7] + row[12:]:
            raise ValueError("Changed roster input or result for " + name)
    if {row[1] for row in rows if row[10] == "skipped"} != EXTRA | LARGE:
        raise ValueError("Unexpected original direct model coverage")


def compare(work: Path, out: Path, lean: Path, env: dict, jobs: int) -> bytes:
    rows = examples.parse((work / "admission.tsv").read_bytes())
    cases = list(corpus())
    match_inputs(cases, rows)
    labels = [case[0] for case in cases]
    run = [lean, "-t0", "-s", "1048576", "--run"]
    commands = {
        "Rust": [out / "roster", "--regions"],
        "Lean": [lean, "-t0", "--run", "RosterCli.lean", "--regions"],
        "direct": [*run, work / "joint/RunAdmission.lean"],
        "cached": [*run, out / "RunView.lean"],
    }

    def execute(batch):
        kind, indices = batch
        paths = [f for i in indices for f in pairs[i]]
        response = subprocess.check_output(commands[kind] + paths, cwd=work / "formal",
                                           env=env, text=True).splitlines()
        observations = {}
        for i, actual in zip(indices, response, strict=True):
            decision = check_regions(kind, cases[i], actual)
            if decision != rows[i][6]:
                raise ValueError("Replay disagrees on " + labels[i])
            observations[i] = actual
        name = labels[indices[0]] if len(indices) == 1 else f"{len(indices)} cases"
        print(kind, name, "passed", flush=True)
        return kind, observations

    with tempfile.TemporaryDirectory(prefix="roster-cases-") as tmp:
        pairs = []
        for i, (_, st, proof, _) in enumerate(cases):
            files = (Path(tmp) / f"{i}.s", Path(tmp) / f"{i}.p")
            files[0].write_bytes(st)
            files[1].write_bytes(proof)
            pairs.append(files)
        all_ids = list(range(len(cases)))
        # Start the byte-limit inputs early. Returning a 1 MiB slice is slow
        # in the interpreter even with constant-time access to individual bytes.
        batches = [("cached", [i for i in all_ids if labels[i] not in LARGE])]
        batches += [("cached", [i]) for i in all_ids if labels[i] in LARGE]
        batches += [("direct", [i]) for i in all_ids if labels[i] in EXTRA]
        batches += [("Rust", all_ids), ("Lean", all_ids)]
        results = {name: {} for name in commands}
        with ThreadPoolExecutor(max_workers=jobs) as pool:
            for kind, observations in pool.map(execute, batches):
                if results[kind].keys() & observations.keys():
                    raise ValueError("Repeated batch")
                results[kind].update(observations)
    return table(rows, results)


def table(rows: list, results: dict) -> bytes:
    """Preserve the distinction between direct, cached and unexecuted inputs."""
    expected = set(range(len(rows)))
    for kind in ("Rust", "Lean", "cached"):
        if results[kind].keys() != expected:
            raise ValueError("Incomplete " + kind + " comparison")
    if results["direct"].keys() != {i for i, row in enumerate(rows) if row[1] in EXTRA}:
        raise ValueError("Incomplete additional direct comparison")
    fields = ("case", "statement_sha256", "input_sha256", "replay_direct_offset",
              "extra_direct", "cached", "rust", "lean")
    lines = ["\t".join(fields)]
    for i, row in enumerate(rows):
        direct = results["direct"].get(i, "skipped")
        values = [results[kind][i] for kind in ("cached", "Rust", "Lean")]
        if len(set(values)) != 1 or (i in results["direct"] and direct != values[0]):
            raise ValueError("Inconsistent results for " + row[1])
        want = "reject" if row[6] == "reject" else " ".join([row[6], *row[12:]])
        if values[0] != want or row[10] not in ("skipped", row[6]):
            raise ValueError("Inconsistent replay record for " + row[1])
        lines.append("\t".join([row[1], row[4], row[5], row[10], direct, *values]))
    return ("\n".join(lines) + "\n").encode()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("replay", type=Path, help="Completed full replay directory")
    parser.add_argument("out", type=Path, help="New directory outside the checkout")
    parser.add_argument("--jobs", type=int, default=2, choices=range(1, 5))
    args = parser.parse_args()
    work, out = args.replay.resolve(strict=True), args.out.resolve()
    report, _, _, _ = snapshot(work)
    if report["source"] != SOURCE or not report["checked"]["full"]:
        raise ValueError("Use a completed replay of the pinned release")
    lean, version, env = official(report)
    print(version, flush=True)
    paths = [str(out), str(work / "joint")]
    paths.extend((work / name / "lean.path").read_text().strip() for name in ("formal", "rust"))
    env.update(LEAN_NUM_THREADS="2", LEAN_PATH=os.pathsep.join(paths))
    derive(work, out)
    # Match verification/check.sh, including its choice of host linker.
    env["PATH"] = os.pathsep.join([str(lean.parent), env["PATH"]])
    native(work, out, env)
    compile_view(out, lean, env)
    # The executions are diagnostic only. Publish their report after kernel success.
    with ThreadPoolExecutor(max_workers=1) as checker:
        fresh = checker.submit(replay, out, lean, env)
        data = compare(work, out, lean, env, args.jobs)
        fresh.result()
    (out / "cases.tsv").write_bytes(data)
    fields = ("LookupView.lean", "RunView.lean", "ViewAudit.lean", "ViewAudit.log",
              "extraction.json", "cases.tsv")
    catalogue = "".join(f"{sha(out / f)}  {f}\n" for f in fields)
    (out / "checksums.txt").write_text(catalogue)
    if catalogue != (HERE / "checksums.txt").read_text():
        raise ValueError("Diagnostic result differs from the pinned record")
    print("Cases SHA-256", sha256(data).hexdigest())
    print("328 roster decisions agree. Direct model coverage is 312 replay plus 9 extra.")
    print("The cached reader covers all 328. Recursion and compact verification are excluded.")


if __name__ == "__main__":
    main()
