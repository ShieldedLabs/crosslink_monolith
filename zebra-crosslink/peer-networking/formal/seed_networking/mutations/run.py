"""Run the unmodified suite, then one named behavioural change at a time."""

import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time
import tomllib


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[4]
TARGET = ROOT / "zebra-crosslink/target/formal-mutations"
SOURCES = ("tenderlink/src/transport.rs", "zebra-crosslink/peer-networking/src/discovery.rs")


def prepare(root, mutations):
    if not mutations:
        raise ValueError("empty mutation list")
    prepared = []
    names = {"baseline"}
    for edit in mutations:
        for field in ("name", "source", "before", "after", "case", "failure"):
            if not isinstance(edit.get(field), str) or not edit[field]:
                raise ValueError(f"missing or empty mutation field: {field}")
        name = edit["name"]
        if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]*", name) or name in names:
            raise ValueError(f"invalid or duplicate mutation name: {name}")
        names.add(name)
        if edit["source"] not in SOURCES:
            raise ValueError("mutation target outside copied sources")
        path = root / edit["source"]
        if not path.resolve().is_relative_to(root.resolve()):
            raise ValueError("mutation target outside copied sources")
        original = path.read_text()
        if original.count(edit["before"]) != 1:
            raise ValueError(f"stale or ambiguous mutation: {name}")
        if edit["before"] == edit["after"] or edit["after"] in original:
            raise ValueError(f"unchanged or colliding mutation: {name}")
        changed = original.replace(edit["before"], edit["after"], 1)
        if changed.count(edit["after"]) != 1:
            raise ValueError(f"ambiguous replacement: {name}")
        prepared.append((edit, path, original, changed))
    return prepared


def link(dest, source):
    try:
        dest.symlink_to(source)
    except OSError:
        # Windows refuses symbolic links to an ordinary account. A directory junction needs
        # no privilege, and nothing edits the files, so a copy of one serves.
        if os.name != "nt":
            raise
        if source.is_dir():
            import _winapi
            _winapi.CreateJunction(str(source), str(dest))
        else:
            shutil.copyfile(source, dest)


def sandbox(root):
    # Keep Cargo's workspace paths intact. Only the two copied source trees are editable.
    for name in ("librustzcash", "clay-rs", "crosslink-visualizer-link", "crosslink-wallet"):
        link(root / name, ROOT / name)
    for name in ("tenderlink", "zebra-crosslink"):
        dest = root / name
        dest.mkdir()
        for item in (ROOT / name).iterdir():
            if item.name in {"target", ".git"}:
                continue
            if item.name in {"src", "peer-networking"}:
                shutil.copytree(item, dest / item.name)
            elif item.name in {"Cargo.toml", "Cargo.lock"}:
                shutil.copyfile(item, dest / item.name)
            else:
                link(dest / item.name, item)


def completed_test(log, failed=False):
    status, passed, failures, result = ("FAILED", 0, 1, "FAILED") if failed else ("ok", 1, 0, "ok")
    starts = re.findall(r"^running (\d+) tests?\r?$", log, re.M)
    summaries = re.findall(r"^test result: [^\r\n]+\r?$", log, re.M)
    tests = re.findall(r"^test (\S+) \.\.\. ([^\r\n]+)\r?$", log, re.M)
    return (starts == ["1"] and tests == [("replay_seed_scenarios", result)]
            and len(summaries) == 1 and re.fullmatch(
                rf"test result: {status}\. {passed} passed; {failures} failed; "
                r"0 ignored; 0 measured; \d+ filtered out; finished in [^\r\n]+\r?",
                summaries[0]) is not None)


def attempt(root, out, cases, mutation=None):
    name = mutation["name"] if mutation else "baseline"
    directory = out / name
    directory.mkdir()
    dataset = directory / "cases.json"
    shutil.copyfile(cases, dataset)
    env = dict(os.environ, SEED_CASES=str(dataset), RUST_BACKTRACE="0")
    env.pop("SEED_CASE", None)
    if mutation:
        env["SEED_CASE"] = mutation["case"]
    profile = os.environ.get("FORMAL_CARGO_PROFILE")
    cmd = ["cargo", "test", "--locked", *(["--profile", profile] if profile else []),
           "--target-dir", str(TARGET), "-p", "peer-networking",
           "--features", "seed-simulation", "--test", "seed_scenarios", "--", "--ignored"]
    start = time.monotonic()
    result = subprocess.run(cmd, cwd=root / "zebra-crosslink", env=env, timeout=900,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    (directory / "cargo.log").write_text(result.stdout)
    if not mutation:
        outcome = "passed" if result.returncode == 0 and completed_test(result.stdout) else "error"
    else:
        marker = f'scenario {mutation["case"]}: {mutation["failure"]}'
        if (result.returncode == 101 and re.search(r"^" + re.escape(marker) + r"\r?$", result.stdout, re.M)
                and completed_test(result.stdout, failed=True)
                and "could not compile" not in result.stdout):
            outcome = "detected"
        else:
            outcome = "survived" if result.returncode == 0 else "error"
    elapsed = round(time.monotonic() - start, 3)
    print(f"{name} {outcome} {elapsed}s", flush=True)
    return dict(name=name, outcome=outcome, seconds=elapsed)


def run(cases, out):
    out.mkdir(parents=True, exist_ok=True)
    mutations = tomllib.loads((HERE / "cases.toml").read_text())["mutation"]
    with tempfile.TemporaryDirectory(prefix="crosslink-seed-") as tmp:
        root = Path(tmp)
        sandbox(root)
        prepared = prepare(root, mutations)
        results = [attempt(root, out, cases)]
        if results[0]["outcome"] != "passed":
            raise RuntimeError(f"baseline failed, see {out}/baseline/cargo.log")
        for edit, path, original, changed in prepared:
            try:
                path.write_text(changed)
                results.append(attempt(root, out, cases, edit))
            finally:
                path.write_text(original)
            (out / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    return all(r["outcome"] == "detected" for r in results[1:])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cases", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    raise SystemExit(0 if run(args.cases.resolve(), args.output.resolve()) else 1)
