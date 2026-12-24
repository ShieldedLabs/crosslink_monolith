#!/usr/bin/env python3
"""Keep the exact signature message prefix and its row builder."""
from pathlib import Path
import hashlib

WIRING = "513f54f04d9c0a00666b34254ce9361397509b3af8460b52466e13b783522965"
PATHS = "d8af52078c12b5fdfa7bb67dff40eb2a2ad4c7d787ca28525a691e61a526773c"


def source(path: Path, pin: str) -> str:
    data = path.read_bytes()
    if hashlib.sha256(data).hexdigest() != pin:
        raise ValueError(f"Unreviewed signer wiring source {path}")
    return data.decode()


def project(engine: Path, output: Path) -> None:
    wiring = source(engine / "src/flat/wiring.rs", WIRING)
    paths = source(engine / "src/flat/v5/paths.rs", PATHS)

    def part(text: str, start: str, stop: str) -> str:
        i = text.index(start)
        return text[i:text.index(stop, i)]

    prefix = part(wiring, "            let name = match &p.finalizer", "            msg\n")
    prefix = "".join(line[4:] for line in prefix.splitlines(keepends=True))
    builder = part(wiring, "struct Builder<W>", "    fn path(")
    path = part(paths, "pub struct Path {", "impl Sink for Vec<Path>")
    output.write_text(
        "#![allow(dead_code, private_bounds, private_interfaces)]\n"
        "trait Wiring {\n"
        + part(wiring, "    fn zero_suffix(&mut self, i: usize, first: usize)", " {\n") + ";\n"
        + part(wiring, "    fn fix_key(&mut self, i: usize, key: [u64; 4])", " {\n") + ";\n"
        + part(wiring, "    fn fix(&mut self, i: usize, j: usize, value: u64);", "    fn copy(")
        + "}\n" + path + builder
        + "    fn message_prefix(&mut self, p: &Path) -> usize {\n"
        + prefix + "        msg\n    }\n}\n"
        + "pub fn root<W: Wiring>(b: &mut Builder<W>, p: &Path) -> usize { b.message_prefix(p) }\n"
    )
