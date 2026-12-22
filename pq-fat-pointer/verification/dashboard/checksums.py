"""Content checksums for one static release, independent of file timestamps."""
from __future__ import annotations

import argparse
from pathlib import Path
import re
import sys

from register.capture import sha

FILE = "checksums.txt"


def catalogue(out: Path) -> bytes:
    directory = out.resolve(strict=True)
    files = {}
    for path in directory.rglob("*"):
        name = path.relative_to(directory).as_posix()
        if path.is_symlink() or not re.fullmatch("[a-zA-Z0-9._/-]+", name):
            raise ValueError("Unexpected release path " + name)
        if name == FILE or path.is_dir():
            continue
        if not path.is_file():
            raise ValueError("Unsupported release entry " + name)
        files[name] = sha(path)
    if not {"index.html", "manual/index.html", "names.json", "register.json", "surface.tsv"} <= files.keys():
        raise ValueError("Missing release components")
    return "".join(f"{files[name]}  {name}\n" for name in sorted(files)).encode("ascii")


def verify(out: Path, expected: str | None = None) -> str:
    path = out / FILE
    current = catalogue(out)
    if current != path.read_bytes():
        raise ValueError("Generated checksums differ from the file list or contents")
    actual = sha(path)
    if expected is not None and expected != actual:
        raise ValueError("This release differs from the requested checksum")
    return actual


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("site", type=Path, help="Directory containing the generated review site")
    parser.add_argument("--expect", required=True, help="SHA-256 of checksums.txt from the trusted record")
    args = parser.parse_args()
    if not re.fullmatch("[0-9a-f]{64}", args.expect):
        parser.error("--expect requires the 64-digit lowercase SHA-256 of checksums.txt")
    print("Matched every static review file to release " + verify(args.site, args.expect))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError) as exc:
        sys.exit(f"Release check failed. {exc}")
