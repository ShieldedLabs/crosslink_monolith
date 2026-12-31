#!/usr/bin/env python3
"""Extract the derived equality for the production verifier's recorded reads."""
from pathlib import Path
import hashlib

PINS = {
    "field.rs": "bb8c840cf2df91a749200678ebbcc495dc735fb4bac64be4176fd00cadb3cae6",
    "merkle.rs": "1fa758beca5c421e249d81b6f8b9f53109cf2c5828cf7a3190ea6b97ebf96dc9",
    "transcript.rs": "21868fbef3e48ba2a8e8f742e4fe993b4088e4292dcb95facc91fca078ae4809",
}

# Keep the exact type declarations, including their PartialEq derives.
RECORDS = {
    "field.rs": ((74, 76), (129, 135)),
    "merkle.rs": ((40, 48),),
    "transcript.rs": ((76, 82),),
}

IMPORTS = {
    "field.rs": {},
    "merkle.rs": {1: b"use crate::field::K;"},
    "transcript.rs": {1: b"use crate::{field::E, merkle::MerklePath};"},
}

ROOT = """mod field;
mod merkle;
mod transcript;

pub fn compare(a: &transcript::Read, b: &transcript::Read) -> bool {
    a == b
}
"""


def project(source: Path, dest: Path) -> dict[str, str]:
    pins = {}
    dest.mkdir(parents=True)
    for name, ranges in RECORDS.items():
        contents = (source / name).read_bytes()
        pins[name] = hashlib.sha256(contents).hexdigest()
        if pins[name] != PINS[name]:
            raise ValueError(f"Unreviewed verifier source {source / name}")
        lines = contents.splitlines(keepends=True)
        retained = {i for start, stop in ranges for i in range(start, stop + 1)}
        imports = IMPORTS[name]
        if not retained.isdisjoint(imports) or max(retained) > len(lines):
            raise ValueError(f"Invalid read projection for {name}")
        (dest / name).write_bytes(b"".join(line if i in retained else imports.get(i, b"") + b"\n"
            for i, line in enumerate(lines[:max(retained)], 1)))
    (dest / "lib.rs").write_text(ROOT)
    return pins
