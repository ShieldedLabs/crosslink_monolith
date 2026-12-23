#!/usr/bin/env python3
"""Assemble the flat native verifier audit over the stock v5 project."""
from pathlib import Path
import re
import shutil
import sys

sys.dont_write_bytecode = True

from workspace import HERE, assemble

IMPORT = re.compile(r"^(?:public )?import +(?:all +)?([\w.]+)", re.M)
EXTERNAL = {"Aeneas", "Clean", "Init", "Lean", "Mathlib", "Std", "Batteries"}


def named_sources():
    for area in ("arithmetic", "equations", "RustLayout"):
        for path in sorted((HERE / area).rglob("*.lean")):
            name = path.stem
            if name.endswith(("Audit", "_Template")) or name == "Debug":
                continue
            if path.parent.name[0].isupper():
                yield f"{path.parent.name}.{name}", path
            elif path.parent.name == "model":
                yield name, path
    for name in ("Wiring", "WireGuard"):
        yield name, HERE.parents[2] / "formal" / f"{name}.lean"


def assemble_full(out):
    assemble(out)
    files = {p.relative_to(out).with_suffix("").as_posix().replace("/", "."): p
             for p in out.rglob("*.lean")}
    for name, path in named_sources():
        existing = files.get(name)
        if existing is not None:
            if path.read_bytes() != existing.read_bytes():
                raise SystemExit(f"duplicate source for {name}: {path} and {existing}")
        else:
            files[name] = path

    visited = set()
    todo = ["WideChecks", "Reduce.Verifier", "RustSignature.Parallel"]
    while todo:
        name = todo.pop()
        if name in visited or name.split(".")[0] in EXTERNAL:
            continue
        if name not in files:
            raise SystemExit(f"missing local module {name}")
        visited.add(name)
        source = files[name]
        todo.extend(IMPORT.findall(source.read_text()))
        target = out / (name.replace(".", "/") + ".lean")
        if target != source:
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, target)

    (out / "FullChecks.lean").write_text(
        "module\npublic import WideChecks\npublic import Reduce.Verifier\n"
        "public import RustSignature.Parallel\n"
    )
    shutil.copyfile(HERE / "equations/reduce/FullAudit.lean", out / "FullAudit.lean")
    visited.add("FullChecks")
    (out / "full-modules.txt").write_text("".join(name + "\n" for name in sorted(visited)))
    config = out / "lakefile.toml"
    text = config.read_text()
    libraries = set(re.findall(r'^name = "([^"]+)"', text, re.M))
    extra = {name.split(".")[0] for name in visited} - libraries
    with config.open("a") as f:
        for name in sorted(extra):
            f.write(f'\n[[lean_lib]]\nname = "{name}"\n')


if __name__ == "__main__":
    assemble_full(Path(sys.argv[1]).resolve())
