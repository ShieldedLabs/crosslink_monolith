"""Prepare review packets and enforce coverage of the exported declaration set."""
from __future__ import annotations

from collections import Counter
from datetime import date
import json
from pathlib import Path
import re
from urllib.parse import urlsplit

from inventory.index import digest as kernel_digest, unique_keys

from . import anchors
from .capture import REGISTER, V, REVISION, read
from .core import (Index, STANDARD, check_digest, closure, digest, evidence_fingerprint,
                   semantic_fingerprint, validate)

FORMAL = {"open", "proved", "conditional", "definition"}
IMPLEMENTATION = {"none", "kernel", "fixtures", "pilot"}
LEGACY = ("reuse", "adapt", "historical")
KINDS = {"def", "theorem", "inductive", "ctor", "recursor"}
PACKET_FIELDS = {"title", "area", "meaning", "question", "limit", "roots", "trust",
                 "implementation", "formal"}


def load_inventory(path: Path) -> Index:
    rows = json.loads(path.read_text(), object_pairs_hook=unique_keys)
    result = {}
    for d in rows:
        name = d["name"]
        if name in result:
            raise ValueError(f"Repeated declaration {name}")
        if d["kind"] not in KINDS:
            raise ValueError(f"Disallowed declaration kind for {name}")
        if d["partial"] and name.endswith("._unsafe_rec"):
            # The compiler emits these additional functions for execution.
            # They can be indexed, but never enter a logical review closure.
            if d["kind"] != "def" or d["unsafe"] or set(d["axioms"]) - STANDARD:
                raise ValueError(f"Invalid compiler helper {name}")
        else:
            validate(d)
        if "kernel" not in d or kernel_digest("statement", d["kernel"]) != d["sha256"]:
            raise ValueError(f"Missing or inconsistent kernel expression for {name}")
        result[name] = d
    if not result:
        raise ValueError("Empty inventory")
    for d in result.values():
        if d["partial"] and d["name"].removesuffix("._unsafe_rec") not in result:
            raise ValueError("Compiler helper without a checked parent")
        deps = set(d["typeDeps"] + d["valueDeps"] + d["proofDeps"])
        if deps.difference(result) != set(d["external"]):
            raise ValueError("Ambiguous or unaccounted dependency of " + d["name"])
    return result


def source(module: str, role: str) -> str:
    if module == "Admission":
        return "verification/Admission.lean"
    if role == "extraction" or module == "PilotDecoded":
        return "verification/rust/proofs/" + module.replace(".", "/") + ".lean"
    return f"formal/{module}.lean"


def modules(index: Index, base: dict, added: dict) -> dict:
    if set(LEGACY) & set(added):
        raise ValueError("Prior classifications must be inherited from the pinned baseline")
    roster = {}
    for role, group in ({k: base[k] for k in LEGACY} | added).items():
        for module, detail in group.items():
            if module in roster or not detail:
                raise ValueError("Repeated or unspecified classification for " + module)
            roster[module] = {"role": role, "detail": detail, "path": source(module, role)}
    seen = {m for d in index.values() for m in [d["module"], *d.get("alsoIn", [])]}
    if set(roster) != seen:
        raise ValueError(f"Missing or unregistered modules {sorted(set(roster) ^ seen)}")
    return roster


def baseline_owner(row: dict, roster: dict) -> str | None:
    """Reconstruct which module named the helper in the original export.

    The exporter accepts multiple origins only for identical generated lemmas.
    Adding a later library may sort before a baseline module. Project the
    complete, sorted owner list onto the baseline before picking its first
    member. All origins still contribute to the per-module locks.
    """
    return next((m for m in [row["module"], *row.get("alsoIn", ())]
                 if roster[m]["role"] in LEGACY), None)


def original_declarations(index: Index, roster: dict, base: dict) -> dict:
    """Check all declarations from the original 39 modules, including private proofs."""
    rows = sorted([d["name"], d["kind"], owner, d["sha256"], d["proofSha256"],
                   sorted(d["axioms"])] for d in index.values()
                  if (owner := baseline_owner(d, roster)) is not None)
    counts = Counter(record[1] for record in rows)
    signature = digest("baseline-lean", rows)
    if (counts["theorem"] != base["theorems"] or counts["def"] != base["definitions"]
            or len(rows) - counts["theorem"] - counts["def"] != base["additional_type_declarations"]
            or signature != base["lean_inventory"]):
        raise ValueError("Declarations changed in the preserved Lean baseline")
    return {"digest": signature, "total": len(rows), "kinds": dict(counts),
            "modules": len({row[2] for row in rows})}


def history(records: dict, packets: dict) -> dict[str, list]:
    if set(records) != {"reviewers", "decisions"}:
        raise ValueError("Malformed human review history")
    people = {}
    for person in records["reviewers"]:
        if (set(person) != {"id", "name", "packets", "appointment"} or not person["name"].strip()
                or not person["id"].strip() or person["id"] in people or not person["packets"]
                or len(set(person["packets"])) != len(person["packets"])
                or set(person["packets"]) - packets.keys()):
            raise ValueError("Ambiguous human reviewer or invalid coverage")
        link(person["appointment"])
        people[person["id"]] = person
    by_id = {code: [] for code in packets}
    for item in records["decisions"]:
        if set(item) != {"id", "person", "decision", "date", "source", "meaning",
                         "evidence", "record", "note", "release", "register"}:
            raise ValueError("Malformed review record")
        person = people.get(item["person"])
        code = item["id"]
        if not person or code not in person["packets"]:
            raise ValueError(f"No designated reviewer for {code}")
        if (item["decision"] not in {"reviewed", "withdrawn"} or
                not REVISION.fullmatch(item["source"]) or not REVISION.fullmatch(item["release"]) or
                not item["note"].strip()):
            raise ValueError(f"Malformed decision for {code}")
        for field in ("register", "meaning", "evidence"):
            check_digest(item[field], code)
        link(item["record"])
        day = date.fromisoformat(item["date"])
        if day.isoformat() != item["date"] or day > date.today():
            raise ValueError("Review dates must be recorded in the past or today")
        if by_id[code] and item["date"] < by_id[code][-1]["date"]:
            raise ValueError("History must be chronological for " + code)
        if item in by_id[code]:
            raise ValueError("Repeated review decision")
        if item["decision"] == "withdrawn":
            prior = by_id[code][-1] if by_id[code] else None
            if (prior is None or prior["decision"] != "reviewed" or
                    any(item[k] != prior[k] for k in ("release", "register", "source", "meaning", "evidence"))):
                raise ValueError("Withdrawal requires a matching active review for " + code)
        by_id[code].append(item.copy())
    return by_id


def link(url: str) -> None:
    parsed = urlsplit(url)
    if parsed.scheme != "https" or not parsed.hostname or parsed.username or parsed.password:
        raise ValueError("Public human decisions require an HTTPS evidence URL")


def review_state(history: list, semantic: str, evidence: str) -> tuple[str, str]:
    """An external human decision is the only path away from pending."""
    if not history or history[-1]["decision"] == "withdrawn":
        return "pending", "unreviewed"
    decision = history[-1]
    if decision["meaning"] != semantic:
        return "stale", "stale"
    return "reviewed", "same" if decision["evidence"] == evidence else "changed"


def validate_packet(index: Index, code: str, packet: dict, boundaries: dict) -> None:
    if not re.fullmatch(r"[A-Z]+-[0-9]{2}", code) or set(packet) != PACKET_FIELDS:
        raise ValueError("Unexpected review packet fields for " + code)
    if packet["formal"] not in FORMAL or packet["implementation"] not in IMPLEMENTATION:
        raise ValueError("Invalid status for " + code)
    for key in PACKET_FIELDS - {"roots", "trust"}:
        if not packet[key].strip():
            raise ValueError("Empty review text for " + code)
    for key in ("roots", "trust"):
        names = packet[key]
        if not isinstance(names, list) or not names or len(set(names)) != len(names):
            raise ValueError("Missing or duplicate " + key + " in " + code)
    if set(packet["trust"]) - boundaries.keys():
        raise ValueError("Unknown assumption in " + code)
    if set(packet["roots"]) - index.keys():
        raise ValueError(f"Missing declarations for {code}: {sorted(set(packet['roots']) - index.keys())}")
    for name in packet["roots"]:
        row = index[name]
        if row["private"] or not row["line"]:
            raise ValueError("Every review root needs a public Lean source location")
    kind = index[packet["roots"][0]]["kind"]
    if (packet["formal"] in {"proved", "conditional"}) != (kind == "theorem"):
        raise ValueError("Status disagrees with the primary Lean declaration for " + code)
    if packet["formal"] == "open" and packet["implementation"] != "none":
        raise ValueError("Open end-to-end goals cannot advertise implementation coverage")


def meaning_inputs(code: str, packet: dict, boundaries: dict, base: dict,
                   checked: dict, rust: bool) -> dict:
    """Reviewers approve meaning and explicit assumptions independently of a build."""
    pins = checked["pins"]
    semantics = {
        "id": code, "packet": packet, "trusted": {
            k: boundaries[k] for k in ["foundation", *packet["trust"]]},
        "lean": pins["lean"], "libraries": pins["formalManifest"],
        "allowlist": sorted(STANDARD),
    }
    if "signature" in packet["trust"]:
        semantics["signature"] = [base["blincs_revision"], base["blincs_spec"]]
    if rust:
        if "extraction" not in packet["trust"]:
            raise ValueError("Undeclared extraction dependency of " + code)
        manifest = checked["extraction"]
        files = manifest["files"]
        semantics["aeneas"] = pins["pilotManifest"]
        semantics["profile"] = manifest["profile"]
        semantics["releaseCfg"] = manifest["release_cfg"]
        semantics["rust"] = {p: files[p] for p in ["src/lib.rs", "Cargo.lock", "Cargo.toml"]}
    return semantics


def packets(index: Index, specification: dict, roster: dict, reviews: dict, base: dict,
            checked: dict) -> dict:
    if set(specification) != {"version", "packet", "trust"} or specification["version"] != 1:
        raise ValueError("Unsupported register version")
    definitions = specification["packet"]
    boundaries = specification["trust"]
    if not definitions or not boundaries.get("foundation"):
        raise ValueError("Empty register or missing foundational assumptions")
    history_by_id = history(reviews, definitions)
    output = {}
    for code, spec in definitions.items():
        validate_packet(index, code, spec, boundaries)
        roots = spec["roots"]
        statements = closure(index, roots)
        proofs = closure(index, roots, proofs=True)
        roles = {roster[m]["role"] for x in proofs
                 for m in [index[x]["module"], *index[x].get("alsoIn", ())]}
        if roles & {"historical", "adapt"}:
            raise ValueError("Excluded or unadapted module in " + code)
        rust = "extraction" in roles
        if spec["implementation"] == "pilot" and (
                not rust or not {"machine", "extraction"} <= set(spec["trust"])):
            raise ValueError("Pilot coverage requires an extraction path and machine assumptions for " + code)
        assumptions = meaning_inputs(code, spec, boundaries, base, checked, rust)
        semantic = semantic_fingerprint(index, roots, assumptions)
        build = evidence_fingerprint(index, roots, {
            "meaning": semantic, "inputs": checked["inputs"], "kernel": checked["kernel"],
            "pins": checked["pins"],
            "extraction": checked["extraction"] if rust else None,
            "checks": {k: checked[k] for k in (
                "fresh", "agreement", "admission", "raw", "full", "examplesDigest", "rosterTests",
                "direct", "regions", "screen", "placements", "compressions", "orderedCalls", "wires",
                "corrupted", "sparse", "layouts", "traced", "signing", "rosters")}})
        hist = history_by_id[code]
        human, artifact = review_state(hist, semantic, build)
        output[code] = {**spec, "meaningHash": semantic, "evidenceHash": build,
                        "human": human, "reviewedBuild": artifact, "history": hist,
                        "semanticCount": len(statements), "evidenceCount": len(proofs),
                        "axioms": sorted({a for n in roots for a in index[n]["axioms"]})}
    return output


def catalog(index: Index, roster: dict, review: dict) -> tuple[dict, str]:
    """Every public source declaration is visible in the review surface.
    Record every compiler-generated name, including helpers, in module locks.
    """
    roots = sorted({r for p in review.values() for r in p["roots"]})
    meaning, proofs = closure(index, roots), closure(index, roots, proofs=True)
    mapping = {}
    for name, row in index.items():
        role = roster[baseline_owner(row, roster) or row["module"]]["role"]
        if name in roots:
            mapping[name] = "review"
        elif name in meaning:
            mapping[name] = "meaning"
        elif name in proofs:
            mapping[name] = "evidence"
        elif role in LEGACY:
            mapping[name] = role
        elif row["partial"]:
            mapping[name] = "compiler"
        else:
            mapping[name] = "support"
    api = ["module\tkind\trole\tdeclaration"]
    for module in sorted(roster):
        owned = [r for r in index.values() if r["module"] == module or module in r.get("alsoIn", [])]
        owned.sort(key=lambda x: x["name"])
        desc = roster[module]
        desc["occurrences"] = len(owned)
        desc["names"] = digest("declarations", [[r["name"], r["kind"], r["private"]]
                                                  for r in owned])
        desc["contents"] = digest("module", [[r["name"], r["sha256"], r["proofSha256"]]
                                               for r in owned])
        for row in owned:
            root = row["name"] in roots
            if (root or (desc["role"] not in LEGACY and row["line"] and not row["private"]
                        and row["kind"] in {"def", "theorem", "inductive"})):
                api.append("\t".join([module, row["kind"], mapping[row["name"]], row["name"]]))
    if set(roots) - {line.split("\t")[-1] for line in api[1:]}:
        raise ValueError("A review root is absent from the public surface")
    return mapping, "\n".join(api) + "\n"


def make(index: Index, checked: dict) -> tuple[dict, dict, str]:
    base = read(V / "baseline.toml")
    roster = modules(index, base, read(REGISTER / "modules.toml"))
    original = original_declarations(index, roster, base)
    specs = read(REGISTER / "packets.toml")
    reviews = read(REGISTER / "reviews.toml")
    review = packets(index, specs, roster, reviews, base, checked)
    anchors.verify(reviews["decisions"])
    mapping, api = catalog(index, roster, review)
    counts = Counter(d["kind"] for d in index.values())
    registry = {"version": 1, "scope": "Flat only. Recursion excluded.",
                "baseline": base["revision"], "original": original, "source": checked["revision"],
                "checked": checked, "summary": {"distinct": len(index), "kinds": dict(counts),
                    "modules": len(roster), "coverage": dict(Counter(mapping.values())),
                    "human": dict(Counter(p["human"] for p in review.values())),
                    "formal": dict(Counter(p["formal"] for p in review.values()))},
                "modules": roster, "trust": specs["trust"], "people": reviews["reviewers"],
                "packets": review}
    return registry, mapping, api
