"""Local, serial NET-S001 checks. Always report failures, optionally propagate a failing exit."""

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
import re
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time

try:
    import tomllib
except ModuleNotFoundError:
    sys.exit("Verification requires Python 3.11 or newer (tomllib).")


ROOT = Path(__file__).resolve().parents[2]
ZEBRA = ROOT / "zebra-crosslink"
REPORTS = ROOT / "formal/reports"
PYTHON = [sys.executable, "-B"]


def prerequisites(tier):
    """Collect setup failures before creating a run directory or invoking any tests."""
    errors = []
    regtest = tier in ("medium", "all")
    required = {
        "git": "Git",
        "cargo": "Rust toolchain",
        "rustc": "Rust compiler",
        "tlc": "TLA+ model checker (tested with TLC 2.19, Nix package tlaplus)",
    }
    if regtest:
        if sys.platform != "linux":
            errors.append("The two-node regtest requires Linux user and network namespaces.")
        required.update(unshare="util-linux", ip="iproute2")
    missing = {tool for tool in required if not shutil.which(tool)}
    for tool, package in required.items():
        if tool in missing:
            errors.append(f"Missing {tool} on PATH ({package}).")

    def probe(command, cwd=ROOT):
        if command[0] in missing:
            return
        try:
            result = subprocess.run(command, cwd=cwd, stdout=subprocess.PIPE,
                                    stderr=subprocess.STDOUT, text=True, timeout=10)
        except (OSError, subprocess.TimeoutExpired) as exc:
            errors.append(f"{command[0]} could not run ({exc}).")
            return
        if command[0] == "tlc":
            # TLC 2.19 returns 1 for help. Check its output, including Java startup.
            if "TLC" in result.stdout and "-config" in result.stdout:
                return
        elif result.returncode == 0:
            return
        detail = result.stdout.strip() or f"exit status {result.returncode}"
        errors.append(f"{' '.join(command)} failed in {cwd} ({detail[:400]}).")

    probe(["git", "rev-parse", "--verify", "HEAD"])
    probe(["cargo", "--version"])
    # rustup can select a different toolchain in the Zebra workspace.
    probe(["cargo", "--version"], ZEBRA)
    probe(["rustc", "--version"], ZEBRA)
    probe(["tlc", "-help"])
    try:
        with socket.socket(socket.AF_INET6, socket.SOCK_DGRAM) as sock:
            sock.bind(("::1", 0))
    except OSError as exc:
        errors.append(f"IPv6 UDP loopback is unavailable ({exc}).")
    if regtest and sys.platform == "linux" and not missing.intersection({"ip", "unshare"}):
        probe(["unshare", "--user", "--map-root-user", "--net", "--", "ip", "-json", "link", "show"])
    return errors


def review_spec(entry):
    """Resolve the named pass conditions to source lines in the review file."""
    key = entry["id"]
    review = entry.get("human_review")
    if not isinstance(review, dict) or not isinstance(review.get("spec"), str):
        raise ValueError(f"{key} requires [property.human_review] with a spec path")
    directory = (ROOT / entry["directory"]).resolve()
    path = Path(review["spec"])
    target = (directory / path).resolve()
    if path.is_absolute() or not target.is_relative_to(directory):
        raise ValueError(f"{key} spec must be inside the property directory")
    if not target.is_file():
        raise FileNotFoundError(f"{key} spec missing: {path}")

    source = target.read_text()
    # Locate top-level TLA+ operators. Add a locator for each new specification language.
    if path.suffix != ".tla":
        raise ValueError(f"{key} unsupported specification language: {path.suffix}")
    lines = {}
    for number, line in enumerate(source.splitlines(), 1):
        match = re.match(r"^(\w+)\s*(?:\([^)]*\))?\s*==", line)
        if match:
            lines[match[1]] = number
    names = set()
    for group in ("statements", "definitions"):
        items = review.get(group)
        if not isinstance(items, list) or (group == "statements" and not items):
            raise ValueError(f"{key} invalid human_review.{group}")
        for name in items:
            if not isinstance(name, str) or name not in lines or name in names:
                raise ValueError(f"{key} missing or duplicate review reference: {name}")
            names.add(name)
    if names != set(lines):
        raise ValueError(f"{key} unlisted spec definitions: {sorted(set(lines) - names)}")
    review["lines"] = lines
    review["sha256"] = hashlib.sha256(source.encode()).hexdigest()


def registry():
    entries = tomllib.loads((ROOT / "formal/properties.toml").read_text())["property"]
    properties = {}
    for entry in entries:
        key = entry["id"]
        if key in properties:
            raise ValueError(f"duplicate property {key}")
        for path in [entry["directory"], *entry["artifacts"].values()]:
            if Path(path).is_absolute() or not (ROOT / path).resolve().is_relative_to(ROOT):
                raise ValueError(f"path must be repository-relative: {path}")
            if not (ROOT / path).exists():
                raise FileNotFoundError(path)
        review_spec(entry)
        questions = entry.get("correspondence")
        if not isinstance(questions, dict) or not questions:
            raise ValueError(f"{key} requires [property.correspondence]")
        for label, question in questions.items():
            if label not in entry["artifacts"] or not isinstance(question, str) or not question.strip():
                raise ValueError(f"{key} invalid correspondence entry: {label}")
        properties[key] = entry
    return properties


def version(*cmd):
    return subprocess.check_output(cmd, cwd=ROOT, text=True).strip()


def fingerprint():
    # HEAD alone does not identify an uncommitted worktree.
    targets = ["formal", "tenderlink/src", "tenderlink/Cargo.toml", "tenderlink/Cargo.lock",
               "zebra-crosslink/network-trace", "zebra-crosslink/peer-networking",
               "zebra-crosslink/zebra-state", "zebra-crosslink/zebrad", "zebra-crosslink/Cargo.*"]
    paths = version("git", "ls-files", "-co", "--exclude-standard", "--", *targets)
    digest = hashlib.sha256()
    for path in sorted(paths.splitlines()):
        if (ROOT / path).is_file() and Path(path).suffix != ".md":
            digest.update(path.encode() + b"\0")
            digest.update(hashlib.sha256((ROOT / path).read_bytes()).digest())
    return digest.hexdigest()


def execute(tier):
    prop = registry()["NET-S001"]
    seed = ROOT / prop["directory"]
    tools = seed / "scenarios"
    traces = seed / "traces"
    (ZEBRA / "target").mkdir(exist_ok=True)
    out = Path(tempfile.mkdtemp(prefix="formal-", dir=ZEBRA / "target"))
    print(f"Advisory run • {out}", flush=True)
    rows = []
    report = dict(property=prop, tier=tier, checks=rows, output=str(out.relative_to(ROOT)),
                  started=datetime.now(timezone.utc).isoformat(timespec="seconds"),
                  head=version("git", "rev-parse", "HEAD"), cargo=version("cargo", "--version"),
                  dirty=bool(version("git", "status", "--porcelain")), digest=fingerprint(),
                  python=sys.version.split()[0], rocksdb=bool(os.getenv("ROCKSDB_LIB_DIR")))
    env = dict(os.environ, RUST_BACKTRACE="0")
    for key in ("SEED_TRACE", "SEED_TRACE_INDEX", "SEED_CASES", "SEED_CASE"):
        env.pop(key, None)

    def run(group, label, cmd, cwd=ZEBRA, extra=None, require=None):
        logfile = out / f"{len(rows) + 1:02}.log"
        start = time.monotonic()
        print(f"{group}  {label}", flush=True)
        with logfile.open("w") as log:
            try:
                process = subprocess.run(cmd, cwd=cwd, env=env | (extra or {}), stdout=log,
                                         stderr=subprocess.STDOUT, timeout=1800)
                ok = process.returncode == 0
            except (OSError, subprocess.TimeoutExpired) as error:
                log.write(str(error))
                ok = False
        if require and require not in logfile.read_text(errors="replace"):
            ok = False
        elapsed = round(time.monotonic() - start, 3)
        print(f"  {'PASS' if ok else 'FAIL'}  {elapsed:.3f}s  {logfile.name}", flush=True)
        rows.append(dict(group=group, name=label, seconds=elapsed, ok=ok, log=logfile.name))
        return ok

    start = time.monotonic()
    cases = str(out / "cases.json")
    peer = ["cargo", "test", "--locked", "-p", "peer-networking"]
    generated = False
    if tier in ("all", "fast", "extensive"):
        generated = run("Fast", "Model checking and case generation",
                        PYTHON + [tools / "generate.py", out])
        if generated:
            report["tlc"] = (out / "SeedReconnect.log").read_text().splitlines()[0]
            report["coverage"] = json.loads((out / "coverage.json").read_text())
    if tier in ("all", "fast"):
        run("Fast", "Peer selection and trace contracts",
            peer + ["--features", "seed-trace", "--lib"], require="test result: ok.")
        run("Fast", "Transport and D28 runtime",
            ["cargo", "test", "--locked", "--features", "seed-trace", "--lib", "--",
             "transport::", "d28::runtime::tests::"], ROOT / "tenderlink", require="test result: ok.")
        run("Fast", "Trace validator regression tests",
            PYTHON + ["-m", "unittest", "-v", "test_trace"], traces, require="OK")
        if generated:
            rust = run("Fast", "Rust virtual clock scenarios",
                       peer + ["--features", "seed-simulation", "--test", "seed_scenarios",
                               "--", "--ignored"], extra={"SEED_CASES": cases}, require="1 passed")
            if rust:
                run("Fast", "TLC replay of named scenarios", PYTHON + [tools / "replay.py", out])
    if tier in ("all", "medium"):
        run("Medium", "Default node compile check", ["cargo", "check", "--locked", "-p", "zebrad"])
        built = run("Medium", "Trace-enabled node build",
                    ["cargo", "build", "--locked", "-p", "zebrad", "--features", "seed-trace"])
        wire = out / "loopback.trace"
        observed = run("Medium", "Loopback packets and production observers",
                       peer + ["--features", "seed-trace", "--test", "seed_reconnect",
                               "--", "--ignored"], extra={"SEED_TRACE": str(wire)}, require="2 passed")
        if observed:
            run("Medium", "TLC replay of loopback packets",
                PYTHON + [traces / "check_trace.py", wire])
        if built:
            run("Medium", "Two-node restart and TLC replay",
                PYTHON + [traces / "run_regtest.py", "--binary", ZEBRA / "target/debug/zebrad",
                          "--output", out / "regtest"])
    if tier in ("all", "extensive") and generated:
        run("Extensive", "Disposable Rust mutations",
            PYTHON + [seed / "mutations/run.py", cases, out / "mutations"])
        mutations = out / "mutations/results.json"
        if mutations.exists():
            report["mutations"] = json.loads(mutations.read_text())

    report["seconds"] = round(time.monotonic() - start, 3)
    report["passed"] = all(row["ok"] for row in rows)
    report["stable"] = report["digest"] == fingerprint()
    content = json.dumps(report, indent=2) + "\n"
    (out / "results.json").write_text(content)
    (REPORTS / "results.json").write_text(content)
    print(f"{'PASS' if report['passed'] else 'FAIL'}  {report['seconds']:.3f}s  "
          f"{REPORTS / 'results.json'}")
    return report["passed"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tier", choices=("all", "fast", "medium", "extensive"), default="all")
    parser.add_argument("--strict", action="store_true", help="exit nonzero for failed checks")
    parser.add_argument("--check-prerequisites", action="store_true",
                        help="check setup for the selected tier and exit without running tests")
    args = parser.parse_args()
    problems = prerequisites(args.tier)
    if problems:
        parser.exit(2, f"Prerequisites failed for {args.tier} (no tests run)\n"
                    + "".join(f"  - {problem}\n" for problem in problems))
    if args.check_prerequisites:
        print(f"Prerequisites passed for {args.tier}.")
        raise SystemExit(0)
    passed = execute(args.tier)
    raise SystemExit(1 if args.strict and not passed else 0)
