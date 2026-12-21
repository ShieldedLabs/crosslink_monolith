#!/usr/bin/env python3
"""Offline metadata check of RX-PC coverage and successful drive exits.

Compiles unchanged Rust slices with noncryptographic/in-memory shims. No Cargo,
network, keys, signature bytes or original artifact writes. See RX_TIMEOUT.md.
"""
import pathlib
import re
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
import correspondence_check as source


def main():
    fragments = {
        "VOTES_ENUM": ("api", "pub enum Votes<'a>"),
        "VOTES_IMPL": ("api", "impl<'a> Votes<'a>"),
        "QUORUM": ("api", "pub fn quorum("),
        "GROUP_VALID": ("core", "fn group_valid_with_outer("),
        "ACCEPTED_VOTE": ("core", "pub(super) fn accepted_vote<'a>("),
        "CLEAR_RX": ("core", "pub(super) fn clear_rx("),
        "INDEX_FRAME": ("core", "pub(super) fn index_frame("),
        "RX_WEIGHT": ("core", "pub(super) fn rx_weight("),
        "INDEX_TIMEOUT": ("core", "pub(super) fn index_timeout("),
        "TIMEOUT_VOTE": ("core", "pub(super) fn timeout_vote("),
        "TIMEOUT_WEIGHT": ("core", "fn timeout_weight("),
        "ROW_MERGE": ("core", "// Independent complete groups repair rows, but never own signing bytes.\n        for position"),
        "POST_TIMEOUT": ("core", "if self.d().step != Step::PreRound\n            && self.d().step != Step::Decided\n            && self.d().timers[3].active"),
        "WITHHOLDS": ("core", "fn withholds("),
        "POLKA_DUE": ("core", "fn polka_due("),
        "DRIVE": ("core", "pub(super) fn drive("),
        "START": ("api", "fn start("),
        "ARM": ("core", "fn arm("),
        "EXPIRED": ("core", "fn expired("),
        "AT": ("api", "fn at(self, kind:"),
        "ROW_WEIGHT": ("api", "fn row_weight("),
        "INSERT_OWN": ("api", "fn insert_own("),
        "VOTE": ("api", "fn vote("),
        "CLEAR_VOLATILE": ("api", "fn clear_volatile("),
    }
    text = (source.HERE / "rx_timeout.rs.in").read_text()
    for name, path in source.SOURCES.items():
        print(f"source {path.relative_to(source.ROOT)} sha256={source.sha(source.TEXT[name])}", flush=True)
    for tag, (name, marker) in fragments.items():
        start, end = source.block(name, marker)
        fragment = source.TEXT[name][start:end]
        source.unique(text, f"@{tag}@")
        text = text.replace(f"@{tag}@", fragment)
        first = source.TEXT[name].count("\n", 0, start) + 1
        last = source.TEXT[name].count("\n", 0, end) + 1
        print(f"slice {tag} {source.SOURCES[name].relative_to(source.ROOT)}:{first}-{last} sha256={source.sha(fragment)}", flush=True)
    core = source.TEXT["core"]
    assert source.unique(core, "self.jump(f, sink)?;") < source.unique(core, fragments["ROW_MERGE"][1])
    assert source.unique(core, fragments["ROW_MERGE"][1]) < source.unique(core, "        self.drive(sink)?;\n        if self.d().step != Step::PreRound")
    assert not re.search(r"@[A-Z_]+@", text)
    text = "mod harness {\n" + text + "\n}\nfn main() { harness::main(); }\n"
    print(subprocess.check_output(["rustc", "--version"], text=True).strip(), flush=True)
    with tempfile.TemporaryDirectory(prefix="rx-timeout-build-", dir=source.HERE) as directory:
        path = pathlib.Path(directory) / "check.rs"
        binary = pathlib.Path(directory) / "check"
        path.write_text(text)
        subprocess.run(["rustc", "--edition=2021", "-O", str(path), "-o", str(binary)], check=True, timeout=60)
        subprocess.run([str(binary)], check=True, timeout=180)


if __name__ == "__main__":
    main()
