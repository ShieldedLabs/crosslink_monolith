#!/usr/bin/env python3
"""Assemble the release roster proofs over the existing admission pilot."""
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.dont_write_bytecode = True
sys.path.insert(0, str(HERE.parent.parent))
from project import project


def assemble(out: Path) -> None:
    project(out)
    for overlay in (HERE.parent / "width.patch", HERE / "admission.patch"):
        subprocess.run(["patch", "-s", "--batch", "--fuzz=0", "-p1", "-i", overlay],
                       cwd=out, check=True)

    proof_parts = {"RosterTree", "StandardMix", "StandardBlock", "StandardRoster",
                   "StandardParts", "StandardChunk", "StandardTree", "CompactCaller",
                   "PathCount", "PathWords", "PathReader", "PathCheck", "PathVector", "RustBinding"}
    for name in proof_parts:
        shutil.copyfile(HERE.parent / f"{name}.lean", out / f"{name}.lean")
    for overlay in ("hash.patch", "front.patch", "paths.patch"):
        subprocess.run(["patch", "-s", "--batch", "--fuzz=0", "-p1", "-i", HERE / overlay],
                       cwd=out, check=True)
    protocol = (out / "FlatProtocol.lean").read_text()
    start = protocol.index("namespace Hash\nopen Blake3Chunk")
    stop = protocol.index("/-- Public framing bytes", start)
    seed = protocol[start:stop].replace("FlatSpec.Bytes", "Bytes")
    (out / "SeedReference.lean").write_text(
        "module\npublic import Blake3Chunk\npublic import PilotDecoded\n\n"
        "@[expose] public section\nnamespace FlatProtocol\n"
        "abbrev Bytes := List UInt8\n\n" + seed + "end Hash\nend FlatProtocol\n")
    keep = {"Pilot", "PilotDecoded", "Blake3Chunk", "SeedReference", "CompactRoot", *proof_parts}
    for source in out.glob("*.lean"):
        if source.stem not in keep:
            source.unlink()
    for source in HERE.glob("*.lean"):
        shutil.copyfile(source, out / source.name)

    shutil.copytree(HERE / "RustInstance", out / "RustInstance")

    config = out / "lakefile.toml"
    existing = config.read_text()
    settings = existing.split("[leanOptions]", 1)[1].split("[[require]]", 1)[0]
    dependencies = existing.split("[[require]]")[1:]
    requirements = "".join("[[require]]" + chunk.split("[[", 1)[0]
                           for chunk in dependencies)
    modules = sorted({p.stem for p in out.glob("*.lean")} - {"NamedRosterAudit"})
    libraries = "".join(f'\n[[lean_lib]]\nname = "{name}"\n' for name in modules)
    config.write_text('name = "NamedRoster"\ndefaultTargets = ["NamedRoster"]\n\n'
                      + "[leanOptions]" + settings + requirements + libraries
                      + '\n[[lean_lib]]\nname = "RustInstance"\nglobs = ["RustInstance.+"]\n')


if __name__ == "__main__":
    assemble(Path(sys.argv[1]).resolve())
