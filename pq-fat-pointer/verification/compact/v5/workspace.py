#!/usr/bin/env python3
"""Build a disjoint v5 project from the historical flat checkpoint."""
from pathlib import Path
import re
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.dont_write_bytecode = True
sys.path.insert(0, str(HERE.parent))
from project import project  # noqa: E402


def check(*cmd, cwd):
    subprocess.run(cmd, check=True, cwd=cwd)


def assemble(out):
    check("sha256sum", "--quiet", "-c", HERE.parent / "inputs.sha256", cwd=HERE.parents[2])
    check("sha256sum", "--quiet", "-c", "source.sha256", cwd=HERE.parent)
    project(out)
    check("patch", "-s", "--batch", "--fuzz=0", "-p1", "-i", HERE / "width.patch", cwd=out)
    for path in sorted(HERE.glob("*.lean")):
        target = out / path.name
        if target.exists() and path.name != "RustRoster.lean":
            raise SystemExit(f"unexpected override {path}")
        shutil.copyfile(path, target)

    # Keep only local modules in the import closure. In particular the v4
    # RustCompact suffix and old sample vectors are never built for v5.
    nested = ("RustWhirLookup", "RustWhirConfig", "RustNonce", "RustChecked", "RustCheckedRows", "RustCheckedFold", "RustWalk", "RustAdapters", "RustInstance", "RustEquations", "RustEntry", "RustExit", "RustDispatch", "RustCheckedReads", "RustCheckedDomain", "RustCheckedVectors", "RustCheckedClaims")
    for name in nested:
        (out / name).mkdir()
        for path in sorted((HERE / name).glob("*.lean")):
            shutil.copyfile(path, out / name / path.name)
    field = out / "RustField"
    field.mkdir()
    fields = HERE / "arithmetic/scalar/RustField"
    for path in sorted(fields.glob("*.lean")):
        if path.name != "Audit.lean":
            shutil.copyfile(path, field / path.name)
    bundle_fields = HERE / "arithmetic/bundle/RustField"
    for name in ("Assoc", "Unit", "EqTable"):
        path = bundle_fields / f"{name}.lean"
        shutil.copyfile(path, field / path.name)
    active = out / "RustActive"
    active.mkdir()
    shutil.copyfile(HERE / "arithmetic/active/RustActive/Prefix.lean", active / "Prefix.lean")
    square = out / "RustSquare"
    square.mkdir()
    for path in sorted((HERE / "arithmetic/square/RustSquare").glob("*.lean")):
        if path.name != "Audit.lean":
            shutil.copyfile(path, square / path.name)
    batch = out / "Batch"
    batch.mkdir()
    for path in sorted((HERE / "equations/batch/Batch").glob("*.lean")):
        if path.name != "Audit.lean":
            shutil.copyfile(path, batch / path.name)
    folders = (batch, square, out, out / "Pilot", field, active, *(out / name for name in nested))
    files = {path.relative_to(out).with_suffix("").as_posix().replace("/", "."): path
             for folder in folders for path in folder.glob("*.lean")}
    included, todo = set(), ["WideAudit"]
    while todo:
        name = todo.pop()
        if name in included:
            continue
        included.add(name)
        for dep in re.findall(r"^(?:public )?import +(?:all +)?([\w.]+)", files[name].read_text(), re.M):
            if dep in files:
                todo.append(dep)
    for name in files.keys() - included:
        rel = files[name].relative_to(out)
        if (HERE / rel).is_file() and rel != Path("LevelRows.lean"):
            raise SystemExit(f"unchecked v5 module {rel}")
        files[name].unlink()
    for source in re.findall(r"^\+\+\+ b/(.+)\.lean$", (HERE / "width.patch").read_text(), re.M):
        if source.replace("/", ".") not in included:
            raise SystemExit(f"unchecked v5 change in {source}")
    roots = sorted(included - {"WideAudit"})
    (out / "modules.txt").write_text("".join(name + "\n" for name in roots))
    config = (out / "lakefile.toml").read_text()
    deps = re.findall(r"^\[\[require\]\].*?(?=^\[\[|\Z)", config, re.M | re.S)
    if len(deps) != 2:
        raise SystemExit("unexpected dependency list")
    header = config.split("defaultTargets =")[0] + 'defaultTargets = ["WideChecks"]\n\n'
    settings = "[leanOptions]" + config.split("[leanOptions]")[1].split("[[require]]")[0]
    for name in nested:
        if f"{name}.Funs" not in included:
            raise SystemExit(f"missing nested extraction {name}")
    entries = "".join(f'[[lean_lib]]\nname = "{name}"\n\n' for name in sorted([*roots, *nested, "RustField", "RustActive", "RustSquare", "Batch"]) if "." not in name)
    (out / "lakefile.toml").write_text(header + settings + "".join(deps) + entries)


if __name__ == "__main__":
    assemble(Path(sys.argv[1]))
