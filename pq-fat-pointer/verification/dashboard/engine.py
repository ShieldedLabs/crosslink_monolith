"""Freeze the *build* graph for the measured Intel flat v3 configuration.

This report is independent of the roster proof pilot. Cargo dependencies are
not a function call graph, a binary analysis or a correspondence proof.
"""
from __future__ import annotations

import os
from pathlib import Path
import re
import subprocess
import sys

from register.capture import ROOT, V, read, sha

TARGET = "x86_64-unknown-linux-gnu"
FILE = "engine-dependencies.tsv"
DOC = V / "ENGINE.md"
LOCK = ROOT / "engine/Cargo.lock"
TABLE = Path(__file__).with_name(FILE)
COLUMNS = ["crate", "version", "source", "registry_sha256", "features", "dependencies"]
ROW = re.compile(r"([0-9]+)([A-Za-z_][A-Za-z0-9_-]*) v([0-9A-Za-z.+-]+)"
                 r"(?: \(proc-macro\))?(?: \((.+)\))?\|([A-Za-z0-9_,.-]*)")


def graph(listing: str, lock: dict, project: Path) -> str:
    """Use a separate ID per package and its exact set of resolved features.

    No two instances share a name at this pin. Refuse to collapse them if
    a later version of Cargo or the dependency set requires disambiguation.
    """
    packages = {(p["name"], p["version"]): p for p in lock["package"]}
    nodes, edges, path = {}, {}, []
    for line in listing.splitlines():
        match = ROW.fullmatch(line)
        if not match:
            raise ValueError("Unrecognised cargo tree output")
        depth, name, version, directory, features = match.groups()
        level = int(depth)
        if level > len(path) or (not level and path):
            raise ValueError("Malformed dependency tree")
        package = packages.get((name, version))
        if not package:
            raise ValueError(f"Missing locked package {name} at {version}")
        if directory:
            repo = Path(directory).resolve()
            if not repo.is_relative_to(project) or "source" in package:
                raise ValueError(f"Unexpected source for {name}")
            source = repo.relative_to(project).as_posix()
            if any(char in source for char in "\t\n\r"):
                raise ValueError("Unsupported source path")
            checksum = ""
        else:
            source = "crates.io"
            checksum = package.get("checksum", "")
            if package.get("source") != "registry+https://github.com/rust-lang/crates.io-index" or \
                    not re.fullmatch("[0-9a-f]{64}", checksum):
                raise ValueError(f"Expected version and registry checksum for {name}")
        row = [name, version, source, checksum, ",".join(sorted(features.split(",")))]
        if nodes.setdefault(name, row) != row:
            raise ValueError(f"Multiple versions, origins or feature sets for {name}")
        path = path[:level]
        if name in path:
            raise ValueError("Cycle in dependency tree")
        edges.setdefault(name, set())
        if path:
            edges[path[-1]].add(name)
        path.append(name)
    if not path or path[0] != "crosslink-engine" or \
            nodes[path[0]][2:] != ["engine", "", "default,host-products"]:
        raise ValueError("Expected the engine default host-products build")
    lines = [COLUMNS] + [nodes[n] + [",".join(sorted(edges[n]))] for n in sorted(nodes)]
    return "".join("\t".join(x or "-" for x in row) + "\n" for row in lines)


def reconstruct() -> str:
    env = dict(os.environ, RUSTFLAGS="-C target-cpu=native")
    env.pop("CARGO_ENCODED_RUSTFLAGS", None)
    args = ["cargo", "tree", "--manifest-path", "engine/Cargo.toml", "--locked",
            "--offline", "--target", TARGET, "--edges", "normal,build", "--prefix",
            "depth", "--no-dedupe", "--format", "{p}|{f}"]
    listing = subprocess.check_output(args, cwd=ROOT, env=env, text=True)
    return graph(listing, read(LOCK), ROOT)


def check() -> None:
    table = reconstruct()
    if TABLE.read_bytes() != table.encode():
        raise ValueError("Intel engine dependency graph changed. Review cargo tree and the lockfile")
    base = read(V / "baseline.toml")
    inputs = ["blincs", "lean", "native-blake3", "statement", "engine"]
    # The benchmark records and prose arrived after the compiled revision.
    # Check the Rust manifests, sources and patches between these revisions.
    for old, new in [(base["binary_revision"], base["revision"]), (base["revision"], "HEAD")]:
        files = subprocess.check_output(
            ["git", "diff", "--relative", "--name-only", old, new, "--", *inputs],
            cwd=ROOT, text=True).splitlines()
        # The formal branch adds two standalone cargo examples. Neither is
        # imported by the engine or enabled by the measured profile.
        fixtures = {"statement/examples/mask_fixture.rs", "statement/examples/witness_check.rs"}
        different = [f for f in files if f.endswith((".rs", ".toml", ".lock", ".patch"))
                     and not (new == "HEAD" and f in fixtures)]
        if different:
            raise ValueError(f"The Rust source baseline changed in {different}")
    doc = DOC.read_text()
    for pin in [base["revision"], base["binary_revision"], base["leanvm"],
                base["leanvm_patched_tree"], sha(LOCK), TARGET]:
        if pin not in doc:
            raise ValueError(f"Missing engine source or build pin {pin}")
    # The source annotations in the reading guide have an executable check.
    # Their correctness as a description of the runtime path needs review.
    links = re.findall(r"\[([A-Za-z_][A-Za-z0-9_]*)\]\(https://github.com/"
                       + re.escape(base["repository"]) + r"/blob/" + base["revision"]
                       + r"/(pq-fat-pointer/[^#()]+\.rs|crosslink_zkp_epoch/src/blincs\.rs)#L(\d+)\)", doc)
    patched = re.findall(r"\x60crates/([\w/]+\.rs):(\d+) · (\w+)\x60", doc)
    if len(links) != 31 or len(patched) != 8:
        raise ValueError("Incomplete entry point guide")
    for name, source, number in links:
        check_line(ROOT.parent / source, number, name)
    for source, number, name in patched:
        check_line(ROOT / "engine/upstream/crates" / source, number, name)


def check_line(file: Path, number: str, name: str) -> None:
    lines = file.read_text().splitlines()
    i = int(number)
    if not (0 < i <= len(lines) and re.search(r"\bfn " + re.escape(name) + r"\b", lines[i - 1])):
        raise ValueError(f"Source location for {name} changed in {file.name}")


if __name__ == "__main__":
    if sys.argv[1:] == ["--print"]:
        sys.stdout.write(reconstruct())
    elif not sys.argv[1:]:
        check()
        print("Checked the Intel engine dependency record and entry points")
    else:
        raise SystemExit("Use python3 -B -m dashboard.engine [--print]")
