#!/usr/bin/env python3
"""Assemble a scratch Lean project from the pinned formal and Aeneas builds."""
import json
from pathlib import Path
import shutil
import sys


HERE = Path(__file__).resolve().parent
V = HERE.parent
FORMAL = V.parent / "formal"
RUST = V / "rust" / "proofs"


def manifest(directory):
    return json.loads((directory / "lake-manifest.json").read_text())


def sources():
    yield RUST / "RustRoster.lean"
    yield RUST / "Pilot.lean"
    yield V / "Admission.lean"
    yield V / "protocol" / "FlatProtocol.lean"
    yield V / "protocol" / "relay" / "FlatRelay.lean"
    yield V / "protocol" / "relay" / "FlatPayload.lean"
    yield V / "protocol" / "public-access" / "FlatPublicView.lean"
    yield from sorted(HERE.glob("*.lean"))


def project(out):
    out.mkdir()
    packages = out / ".lake" / "packages"
    packages.mkdir(parents=True)
    for file in [*FORMAL.glob("*.lean"), FORMAL / "lean-toolchain"]:
        shutil.copyfile(file, out / file.name)
    if (out / "PilotDecoded.lean").read_bytes() != (RUST / "PilotDecoded.lean").read_bytes():
        raise SystemExit("unmatched shared decoded header")
    shutil.copytree(RUST / "Pilot", out / "Pilot")
    base = manifest(FORMAL)
    pins = {p["name"]: p for p in base["packages"]}
    rust = manifest(RUST)
    for dep in rust["packages"]:
        name = dep["name"]
        if name == "aeneas":
            base["packages"].insert(0, dep)
        elif dep["rev"] != pins[name]["rev"]:
            raise SystemExit(f"inconsistent revision for {name}")
    for dep in base["packages"]:
        name = dep["name"]
        root = (RUST if name == "aeneas" else FORMAL) / ".lake" / "packages" / name
        (packages / name).symlink_to(root.resolve(strict=True), target_is_directory=True)
    (out / "lake-manifest.json").write_text(json.dumps(base, indent=1) + "\n")
    config = (FORMAL / "lakefile.toml").read_text()
    other = (RUST / "lakefile.toml").read_text()
    config += "\n[[require]]" + other.split("[[require]]")[1].split("[[lean_lib]]")[0]
    for source in sources():
        if (out / source.name).exists():
            raise SystemExit(f"duplicate module {source.stem}")
        shutil.copyfile(source, out / source.name)
        config += f'\n[[lean_lib]]\nname = "{source.stem}"\n'
    (out / "lakefile.toml").write_text(config)


if __name__ == "__main__":
    project(Path(sys.argv[1]))
