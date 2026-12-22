"""Run the unmodified suite, then one named behavioural change at a time."""

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import tomllib


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[4]
TARGET = ROOT / "zebra-crosslink/target/formal-mutations"
SOURCES = ("tenderlink/src/transport.rs", "zebra-crosslink/peer-networking/src/discovery.rs")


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
    for name in ("librustzcash", "clay-rs", "crosslink-visualizer-link", "crosslink-wallet",
                 "crosslink_zkp", "crosslink_zkp_epoch", "nova-snark"):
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
        outcome = "passed" if result.returncode == 0 and "1 passed" in result.stdout else "error"
    else:
        marker = f'scenario {mutation["case"]}: {mutation["failure"]}'
        if result.returncode == 101 and marker in result.stdout and "1 failed" in result.stdout:
            outcome = "detected"
        else:
            outcome = "survived" if result.returncode == 0 else "error"
    elapsed = round(time.monotonic() - start, 3)
    print(f"{name} {outcome} {elapsed}s", flush=True)
    return dict(name=name, outcome=outcome, seconds=elapsed)


def run(cases, out):
    out.mkdir(parents=True, exist_ok=True)
    mutations = tomllib.loads((HERE / "cases.toml").read_text())["mutation"]
    if not mutations:
        raise ValueError("empty mutation list")
    with tempfile.TemporaryDirectory(prefix="crosslink-seed-") as tmp:
        root = Path(tmp) / "repo"
        root.mkdir()
        # Epoch's pinned checkout sits beside the repository. Keep that relative path valid
        # in this temporary copy, including when Cargo inspects every workspace member.
        link(Path(tmp) / "epoch_measure", ROOT.parent / "epoch_measure")
        sandbox(root)
        results = [attempt(root, out, cases)]
        if results[0]["outcome"] != "passed":
            raise RuntimeError(f"baseline failed, see {out}/baseline/cargo.log")
        for edit in mutations:
            if edit["source"] not in SOURCES:
                raise ValueError("mutation target outside copied sources")
            path = root / edit["source"]
            original = path.read_text()
            if not path.resolve().is_relative_to(root) or original.count(edit["before"]) != 1:
                raise ValueError(f'stale or ambiguous mutation: {edit["name"]}')
            try:
                path.write_text(original.replace(edit["before"], edit["after"]))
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
