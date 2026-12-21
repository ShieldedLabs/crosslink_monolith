"""Rebuild Tenderlink's Lean modules and audit their existing #print axioms reports."""

import argparse
from graphlib import TopologicalSorter
import os
from pathlib import Path
import re
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
STANDARD = {"propext", "Classical.choice", "Quot.sound"}


def audit(name, source, output):
    reports = re.findall(r"^'([^']+)' (?:depends on axioms:\s*\[([^]]*)\]|"
                         r"does not depend on any axioms)", output, re.M)
    expected = re.findall(r"^#print axioms (\S+)", source, re.M)
    if len(reports) != len(expected):
        raise ValueError(f"{name}: expected {len(expected)} axiom reports, found {len(reports)}")
    for (theorem, axioms), requested in zip(reports, expected):
        if theorem != requested and not theorem.endswith("." + requested):
            raise ValueError(f"{name}: missing report for {requested}, got {theorem}")
        unexpected = {a.strip() for a in axioms.split(",") if a.strip()} - STANDARD
        if unexpected:
            raise ValueError(f"{theorem}: unexpected axioms {sorted(unexpected)}")
    if "sorryAx" in output or "declaration uses 'sorry'" in output:
        raise ValueError(f"{name}: incomplete proof")
    return len(reports)


def check(modules=(), examples=()):
    """Build dependencies once, then kernel-check any generated trace examples."""
    sources = {p.stem: p.read_text(encoding="utf-8") for p in sorted(HERE.glob("*.lean"))}
    order = TopologicalSorter()
    pending = set(modules or sources)
    seen = set()
    while pending:
        name = min(pending)
        pending.remove(name)
        seen.add(name)
        if name not in sources:
            raise ValueError(f"unknown Lean module {name}")
        # Local imports in this directory are single, unqualified module names.
        deps = sources.keys() & set(re.findall(r"^import (\w+)$", sources[name], re.M))
        order.add(name, *sorted(deps))
        pending.update(deps - seen)
    subprocess.run(["lean", "--version"], check=True)
    with tempfile.TemporaryDirectory() as tmp:
        env = dict(os.environ, LEAN_PATH=tmp)
        total = 0
        def compile_one(name, directory, source):
            result = subprocess.run(
                ["lean", "-j", "2", "-t", "0", "-Dpp.fullNames=true",
                 "-o", str(Path(tmp) / f"{name}.olean"), f"{name}.lean"],
                cwd=directory, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                text=True, timeout=600,
            )
            if result.returncode:
                raise SystemExit(result.stdout)
            count = audit(name, source, result.stdout)
            print(f"{name}: checked {count} axiom reports", flush=True)
            return count

        for name in order.static_order():
            total += compile_one(name, HERE, sources[name])
        for i, source in enumerate(examples):
            name = f"Capture{i}"
            (Path(tmp) / f"{name}.lean").write_text(source, encoding="utf-8")
            total += compile_one(name, tmp, source)
        print(f"PASS: {total} reports")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("modules", nargs="*", help="module names without .lean (default all)")
    try:
        check(parser.parse_args().modules)
    except ValueError as exc:
        parser.error(str(exc))
