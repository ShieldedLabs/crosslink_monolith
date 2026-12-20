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
DIRECT = {"Blake3Chunk"}
INDEXED = {"ApplicationHash", "Compression"}
# The proof of the second half of G uses Batteries.Data.Vector.Lemmas.
# Both executable algorithms below remain limited to Init.
HASH_PROOF = DIRECT | INDEXED | {"Blake3Agreement", "Blake3"}
HASH_LIBRARY = {"Init", "Mathlib", "Batteries"}
HASH_LINKS = {
    "Blake3Agreement.keyed": ("Blake3Chunk.keyed", "ApplicationHash.xof"),
    "Blake3Agreement.derive": ("Blake3Chunk.derive", "ApplicationHash.derive"),
    "Blake3Agreement.gates": ("Blake3Chunk.compress", "FatPointer.Blake3.wires"),
}

# Allowed local modules and namespaces of directly referenced imported Lean
# declarations. Imported library internals remain pinned external dependencies.
SCOPE = {
    "FlatContract.screen": ("Public structure", {"FlatStatement", "FlatPublic"}, {"Init", "Mathlib"}),
    "FlatContract.Caller.read": ("Public statement reader", {"FlatStatement", "FlatPublic", "RosterSpec"},
                                  {"Init", "Mathlib"}),
    "RosterSpec.Admits": ("Admission specification", SHARED, MATH),
    "RosterReference.check": ("Independent reader", REFERENCE, {"Init"}),
    "RustRoster.prefix_len": ("Extracted reader", PILOT, {"Init", "Aeneas"}),
    "RustPilot.execute": ("Direct model test adapter", PILOT | {"Pilot"}, {"Init", "Aeneas"}),
    "Admission.execute_agrees": ("Executable agreement theorem", REFERENCE_PROOF | RUST_PROOF,
                                   MATH | {"Aeneas"}),
    "RosterReference.check_iff": ("Lean correctness proof", REFERENCE_PROOF, MATH),
    "Admission.rust_bytes": ("Rust correctness proof", RUST_PROOF, MATH | {"Aeneas"}),
    "Admission.agree": ("Agreement theorem", REFERENCE_PROOF | RUST_PROOF, MATH | {"Aeneas"}),
    "Blake3Chunk.keyed": ("Direct keyed BLAKE3", DIRECT, {"Init"}),
    "Blake3Chunk.derive": ("Direct key derivation", DIRECT, {"Init"}),
    "ApplicationHash.xof": ("Indexed keyed BLAKE3", INDEXED, {"Init"}),
    "ApplicationHash.derive": ("Indexed key derivation", INDEXED, {"Init"}),
    "Blake3Agreement.keyed": ("Keyed window agreement", HASH_PROOF, HASH_LIBRARY),
    "Blake3Agreement.derive": ("Derivation agreement", HASH_PROOF, HASH_LIBRARY),
    "Blake3Agreement.gates": ("Wire equations and direct compression", HASH_PROOF, HASH_LIBRARY | {"Clean"}),
    "WotsPlacement.Matches": ("Independent placement equations", {"WotsPlacement"}, {"Init", "Mathlib"}),
    "FatPointer.Wots.digits": ("Greedy placement decoder", {"Unrank"}, {"Init", "Mathlib"}),
    "WotsAgreement.matches_iff": ("Uniqueness and decoder agreement",
                                  {"WotsPlacement", "WotsAgreement", "Unrank", "Wots", "SignatureSpec"},
                                  {"Init", "Mathlib"}),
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
    # The adapter's length bound uses Eq.trans_le in a separate proof.
    # Keep Mathlib out of the executable computation and the generated model.
    if proofs and root == "RustPilot.execute":
        libraries = libraries | {"Mathlib"}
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
    if "FlatContract.screen" not in meanings["FlatContract.Caller.read"]:
        raise ValueError("The public reader must include the structural screen")
    if "RustRoster.prefix_len" not in meanings["RustPilot.execute"]:
        raise ValueError("The model adapter must invoke the generated function")
    if not {"RustPilot.execute", "RosterReference.check"} <= meanings["Admission.execute_agrees"]:
        raise ValueError("The executable comparison must refer to both decisions")
    if not {"RustPilot.packed_eq", "RustPilot.execute_correct", "RosterReference.check_iff"} <= \
            all_names["Admission.execute_agrees"]:
        raise ValueError("The executable comparison needs the input conversion and correctness proofs")
    overlap = all_names["RosterReference.check_iff"] & all_names["Admission.rust_bytes"]
    if {index[n]["module"] for n in overlap} - SHARED:
        raise ValueError("A shared proof term is outside the admission specification")
    for proof, endpoints in HASH_LINKS.items():
        if not set(endpoints) <= meanings[proof]:
            raise ValueError(f"{proof} no longer joins the direct and modeled hash definitions")
    if "Blake3Agreement.compression" not in all_names["Blake3Agreement.gates"] or \
            "FatPointer.Blake3.wires_iff" not in all_names["Blake3Agreement.gates"]:
        raise ValueError("The gate proof must use both the wire and compression proofs")
    if not {"WotsPlacement.Matches", "FatPointer.Wots.digits"} <= meanings["WotsAgreement.matches_iff"]:
        raise ValueError("Placement agreement needs both the equations and the decoder")
    return {"entries": items, "shared": sorted(overlap)}
