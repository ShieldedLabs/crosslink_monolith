#!/usr/bin/env python3
"""Neutral tenderlink source inventory/drift checks; not a Rust control-flow proof.

Reads only the four named Engine implementation blocks and emits JSON to stdout.
The brace extractor is trusted for these reviewed bodies, not a general Rust lexer.
No engine execution, keys, storage, network, compilation, or attack traces.
"""
import hashlib
import json
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[2]
FILES = ["tenderlink/src/engine.rs", "tenderlink/src/engine/core.rs",
         "tenderlink/src/engine/recovery.rs", "tenderlink/src/engine/gossip.rs"]
COMPANIONS = ["tenderlink/src/engine/runtime.rs", "tenderlink/src/engine/durable.rs",
              "tenderlink/src/engine/atomic.rs", "tenderlink/src/engine/chain.rs",
              "tenderlink/src/engine/runtime/payload.rs"]
PUBLIC = {
    "boot", "emission", "set_emission", "storage", "into_storage", "view",
    "prevotes", "precommits", "is_active", "local_index", "checkpoint",
    "publication_checkpoint", "init", "proposal_tag", "supply_proposal",
    "receive", "body_tag", "validity", "elapse", "recover",
    "recover_with_emission", "status", "gap_for", "serve",
}
CALLERS = {
    "start": {"init_inner", "receive_inner", "jump", "drive",
              "elapse_coalesced_inner", "elapse_inner"},
    "vote": {"drive"},
    "materialize": {"vote", "start", "drive", "recover_inner"},
    "complete_proposal": {"supply_inner", "recover_inner"},
    "drive": {"init_inner", "supply_inner", "receive_inner", "validity_inner", "periodic",
              "elapse_inner", "elapse_coalesced_inner", "recover_inner"},
}


def block(text, start):
    opening = text.index("{", start)
    depth, end = 1, opening + 1
    while depth:
        if end == len(text):
            raise ValueError("unbalanced reviewed block")
        depth += (text[end] == "{") - (text[end] == "}")
        end += 1
    return text[start:end], end


def main():
    methods = {}
    pins = {}
    for path in FILES + COMPANIONS:
        raw = (ROOT / path).read_bytes()
        pins[path] = hashlib.sha256(raw).hexdigest()
        if path not in FILES:
            continue
        text = raw.decode()
        marker = "impl<S: Storage> Engine<S> {"
        assert text.count(marker) == 1, (path, "nonunique Engine impl")
        start = text.index(marker)
        impl, _ = block(text, start)
        for match in re.finditer(r"^    (?P<visibility>pub(?:\(super\))? )?fn (?P<name>\w+)", impl, re.M):
            name = match["name"]
            assert name not in methods, (path, "duplicate method", name)
            code, end = block(impl, match.start())
            absolute = start + match.start()
            line = text.count("\n", 0, absolute) + 1
            calls = [{"callee": c[1],
                      "line": line + code.count("\n", 0, c.start())}
                     for c in re.finditer(r"self\.(\w+)\s*\(", code)]
            methods[name] = {
                "file": path, "line": line,
                "end_line": line + code.count("\n"),
                "visibility": (match["visibility"] or "private").strip(),
                "sha256": hashlib.sha256(code.encode()).hexdigest(),
                "calls": calls, "code": code,
            }
    public = {n for n, m in methods.items() if m["visibility"] == "pub"}
    assert public == PUBLIC, {"unexpected": sorted(public - PUBLIC),
                              "missing": sorted(PUBLIC - public)}
    for target, expected in CALLERS.items():
        actual = {n for n, m in methods.items()
                  if any(c["callee"] == target for c in m["calls"])}
        assert actual == expected, (target, sorted(actual), sorted(expected))
    for wrapper, inner in {
        "init": "init_inner", "supply_proposal": "supply_inner",
        "validity": "validity_inner", "elapse": "elapse_inner",
        "elapse_coalesced": "elapse_coalesced_inner", "serve": "serve_inner",
    }.items():
        code = methods[wrapper]["code"]
        assert f"self.{inner}(" in code and "self.finish(r)" in code, wrapper
    for inner in ("receive_inner", "supply_inner", "validity_inner", "elapse_inner",
                  "elapse_coalesced_inner", "recover_inner", "serve_inner"):
        assert "self.check()?;" in methods[inner]["code"], inner
    assert "if !self.active" in methods["init_inner"]["code"]
    assert "self.finish(r)" in methods["receive_body"]["code"]
    assert "e.finish(r)?;" in methods["recover_with_emission"]["code"]
    for name in ("checkpoint", "publication_checkpoint"):
        code = methods[name]["code"]
        assert "if !self.active" in code and "self.finish(r)" in code
        assert "map_err(|_| Error::Storage)" in code
    for method in methods.values():
        del method["code"]
    print(json.dumps({
        "scope": "static inventory and textual drift assertions, NOT a control-flow proof",
        "public_method_count": len(public), "checks": "PASS",
        "source_sha256": pins, "reviewed_callers": {k: sorted(v) for k, v in CALLERS.items()},
        "methods": methods,
    }, indent=2) + "\n", end="")


if __name__ == "__main__":
    main()
