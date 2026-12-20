"""Require every local proof library to be built, audited and replayed."""

import os
from pathlib import Path
import sys
import tomllib


# These are executables, not proof libraries. Keep the exclusion list explicit.
scripts = {
    "Audit", "Blake3Vectors", "CheckCompression", "CheckWireMatrix", "EncodingVectors",
    "FlatVectors", "MergeVectors", "UnrankVectors", "Vectors", "WotsVectors",
    "DeclarationExport", "PublicCli", "RosterComparisonCli", "RosterCli", "SigningVectors", "SignatureVectors", "WitnessCli",
}


def check(source: Path, build: Path) -> None:
    expected = set()
    for folder, dirs, names in os.walk(source):
        dirs[:] = [name for name in dirs if name != ".lake"]
        for name in names:
            if name.endswith(".lean"):
                expected.add(str((Path(folder) / name).relative_to(source).with_suffix("")))
    expected -= scripts
    config = tomllib.loads((build / "lakefile.toml").read_text())
    audit = (build / "audit.log").read_text().splitlines()
    audited = [line.split()[2:] for line in audit if line.startswith("Audited modules ")]
    if len(audited) != 1:
        sys.exit("Missing or repeated kernel audit summary")
    compiled = (build / ".lake/build/lib/lean").glob("*.olean")
    groups = {
        "proof libraries": [lib["name"] for lib in config["lean_lib"]],
        "default targets": config["defaultTargets"],
        "kernel audit": audited[0],
        "replay inputs": [file.stem for file in compiled if file.stem != "Audit"],
    }
    for label, names in groups.items():
        if set(names) != expected or len(names) != len(expected):
            sys.exit(f"Inconsistent {label}, missing {sorted(expected - set(names))}, "
                     f"extra {sorted(set(names) - expected)}, "
                     f"duplicates {sorted(n for n in set(names) if names.count(n) > 1)}")


if __name__ == "__main__":
    check(Path(__file__).resolve().parent, Path(sys.argv[1]))
