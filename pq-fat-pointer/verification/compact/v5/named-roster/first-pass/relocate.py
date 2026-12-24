#!/usr/bin/env python3
"""Assemble the checked historical dependency closure beside the release models."""
from pathlib import Path
import re
import sys

IMPORT = re.compile(r"^(?P<keyword>(?:public )?import +(?:all +)?)(?P<dep>[\w.]+)", re.M)

# These nominal declarations differ between the historical and release projects.
NAMESPACES = {
    "Compact": "HistoricalCompact",
    "FlatProtocol": "HistoricalProtocol",
    "RustPilot": "HistoricalPilotCore",
    "Pilot": "HistoricalPilot",
    "RustRoster": "HistoricalRoster",
    "RustPaths": "HistoricalPaths",
    "RustDecode": "HistoricalDecode",
    "RustBinding": "HistoricalBinding",
    "RustInstance": "HistoricalInstance",
    "RustEquations": "HistoricalEquations",
    "RustEntry": "HistoricalEntry",
    "RustExit": "HistoricalExit",
}
NAMESPACE = re.compile(r"(?<![\w.])(" + "|".join(map(re.escape, NAMESPACES)) + r")(?!\w)")
SHARED = {"Blake3Chunk"}


def sources(root: Path) -> dict[str, Path]:
    return {
        p.relative_to(root).with_suffix("").as_posix().replace("/", "."): p
        for p in root.rglob("*.lean")
        if not p.relative_to(root).parts[0].startswith(".")
    }


def relocate(release: Path, historical: Path, *extra: str) -> None:
    old = sources(historical)
    new = sources(release)
    for name in SHARED:
        if new[name].read_bytes() != old[name].read_bytes():
            raise ValueError(f"Shared proof changed in {name}")
    closure = set()
    todo = ["NativeCaller", "NativeSecond", *extra]
    while todo:
        name = todo.pop()
        if name not in old or name in closure:
            continue
        closure.add(name)
        todo.extend(match["dep"] for match in IMPORT.finditer(old[name].read_text()))

    renamed = {name: "Legacy." + name for name in closure - SHARED}
    for name, module in sorted(renamed.items()):
        text = old[name].read_text()
        text = IMPORT.sub(lambda m: m["keyword"] + renamed.get(m["dep"], m["dep"]), text)
        # Imports moved to Legacy and their dotted suffixes escape this substitution.
        text = NAMESPACE.sub(lambda m: NAMESPACES[m[0]], text)
        # Aeneas generates some global discriminant names using just the enum name.
        text = re.sub(r"\bInputPathError\b", "HistoricalInputPathError", text)
        if name == "RustPaths":
            header, body = text.split("namespace HistoricalPaths", 1)
            text = header + "namespace HistoricalPaths" + re.sub(r"\bError\b", "HistoricalPathError", body)
        else:
            text = text.replace("HistoricalPaths.Error", "HistoricalPaths.HistoricalPathError")
        dest = release / Path(*module.split(".")).with_suffix(".lean")
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(text)
    with (release / "lakefile.toml").open("a") as config:
        config.write('\n[[lean_lib]]\nname = "Legacy"\nglobs = ["Legacy.+"]\n')
    print(f"{len(renamed)} relocated historical modules")


if __name__ == "__main__":
    relocate(Path(sys.argv[1]), Path(sys.argv[2]), *sys.argv[3:])
