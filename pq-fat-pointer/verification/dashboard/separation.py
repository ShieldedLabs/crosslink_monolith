"""Check separation in the elaborated local Lean dependency graph.

This is a release check over compiler exports, separate from a kernel theorem.
It considers both statement dependencies and the additional proof terms. It
does not inspect native implementations, macro execution or runtime linking.
"""
from __future__ import annotations

from register.core import Index, closure

SHARED = {"FlatRoster", "RosterSpec"}
REFERENCE = {"RosterReference"}
PILOT = {"RustRoster"}
REFERENCE_PROOF = SHARED | REFERENCE | {"RosterConformance"}
RUST_PROOF = SHARED | PILOT | {"Admission", "Pilot", "Pilot.Header", "Pilot.Read", "Pilot.Rows",
                                "Pilot.Tally", "PilotBridge", "PilotDecoded"}
APPLICATION = {"ApplicationHash", "Compression", "FlatApplication", "FlatStatement",
               "RosterSpec", "SignatureLayout", "SignatureSpec", "Unrank", "Wots"}
MATH = {"Init", "Mathlib", "Clean"}

# Allowed local modules and namespaces of directly referenced imported Lean
# declarations. Imported library internals remain pinned external dependencies.
SCOPE = {
    "RosterSpec.Admits": ("Admission specification", SHARED, MATH),
    "RosterReference.check": ("Independent reader", REFERENCE, {"Init"}),
    "RustRoster.prefix_len": ("Extracted reader", PILOT, {"Init", "Aeneas"}),
    "RosterReference.check_iff": ("Lean correctness proof", REFERENCE_PROOF, MATH),
    "Admission.rust_bytes": ("Rust correctness proof", RUST_PROOF, MATH | {"Aeneas"}),
    "Admission.agree": ("Agreement theorem", REFERENCE_PROOF | RUST_PROOF, MATH | {"Aeneas"}),
    "FlatSpec.ValidFatPointer": ("Application relation", APPLICATION, MATH),
    "FlatSpec.Disclosed.checkArrays": ("Disclosed witness checker", APPLICATION |
        {"DisclosedVote", "FlatWitness", "WitnessEncoding"}, MATH),
}


def inspect(index: Index, root: str, graph: set[str], *, proofs: bool) -> dict:
    _, local, libraries = SCOPE[root]
    fields = ("typeDeps", "valueDeps", "proofDeps") if proofs else ("typeDeps", "valueDeps")
    used = {index[n]["module"] for n in graph}
    references = {d for n in graph for f in fields for d in index[n][f] if d not in index}
    origins = {index[n]["external"][d].split(".", 1)[0]
               for n in graph for f in fields for d in index[n][f] if d not in index}
    if used - local:
        raise ValueError(f"Unexpected local dependency of {root} in {sorted(used - local)}")
    if origins - libraries:
        raise ValueError(f"Unexpected imported dependency of {root} in {sorted(origins - libraries)}")
    return {"count": len(graph), "modules": sorted(used),
            "external": len(references), "libraries": sorted(origins)}


def review(index: Index) -> dict:
    items = []
    all_names, meanings = {}, {}
    for root, (title, _, _) in SCOPE.items():
        meaning = closure(index, [root])
        proof = closure(index, [root], proofs=True)
        all_names[root] = proof
        meanings[root] = meaning
        items.append({"name": root, "title": title,
                      "meaning": inspect(index, root, meaning, proofs=False),
                      "all": inspect(index, root, proof, proofs=True)})

    # The two proofs must actually use their respective decisions and the
    # same specification. The agreement theorem must depend on both proofs.
    for proof, algorithm in [("RosterReference.check_iff", "RosterReference.check"),
                             ("Admission.rust_bytes", "RustRoster.prefix_len")]:
        if not {"RosterSpec.Admits", algorithm} <= meanings[proof]:
            raise ValueError(f"{proof} no longer joins {algorithm} to the admission specification")
    if not {"RosterReference.check_iff", "Admission.rust_bytes"} <= all_names["Admission.agree"]:
        raise ValueError("The agreement proof no longer depends on both correctness proofs")
    overlap = all_names["RosterReference.check_iff"] & all_names["Admission.rust_bytes"]
    if {index[n]["module"] for n in overlap} - SHARED:
        raise ValueError("A shared proof term is outside the admission specification")
    return {"entries": items, "shared": sorted(overlap)}
