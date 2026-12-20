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
DISCLOSED = APPLICATION | {"DisclosedVote", "FlatWitness", "WitnessEncoding"}
COMPARISON = DISCLOSED | REFERENCE | {"FlatPublic", "FlatRosterComparison"}
COMPARISON_PROOF = COMPARISON | REFERENCE_PROOF | {"FlatContract", "RosterEncoding", "PilotBridge"}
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
    "RosterSpec.Parts": ("Returned byte sequences", SHARED, MATH),
    "RosterReference.admit": ("Independent reader with regions", REFERENCE, {"Init"}),
    "RosterReference.admit_iff": ("Lean split correctness", REFERENCE_PROOF, MATH),
    "RustRoster.admit": ("Generated slice operations", PILOT, {"Init", "Aeneas"}),
    "RustPilot.admit_spec": ("Rust split correctness", RUST_PROOF, MATH | {"Aeneas"}),
    "RustPilot.executeParts": ("Direct model with regions", PILOT | {"Pilot", "Pilot.Read"}, {"Init", "Aeneas"}),
    "Admission.executeParts_agrees": ("Executable region comparison", REFERENCE_PROOF | RUST_PROOF,
                                       MATH | {"Aeneas"}),
    "Admission.admit_agrees": ("Slice agreement theorem", REFERENCE_PROOF | RUST_PROOF,
                                MATH | {"Aeneas"}),
    "Admission.admit_typed": ("Typed region theorem",
                               REFERENCE_PROOF | RUST_PROOF | {"RosterEncoding", "FlatStatement"},
                               MATH | {"Aeneas"}),
    "Admission.bad_lengths": ("Length guards", PILOT | {"Admission"}, MATH | {"Aeneas"}),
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
    "FlatSpec.Disclosed.checkArrays": ("Disclosed witness checker", DISCLOSED, MATH),
    "FlatContract.RosterComparison.checkArrays": ("Caller and raw roster comparison", COMPARISON, MATH),
    "FlatContract.RosterComparison.fixed_iff": ("Exact roster for a fixed statement", COMPARISON_PROOF, MATH),
    "Admission.compare_rosters": ("Substitution of Rust admission",
                                    COMPARISON_PROOF | RUST_PROOF, MATH | {"Aeneas"}),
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
    # In the test adapter, allow the returned byte conversion from Pilot.Read.
    # No other helper from that module belongs in this direct comparison.
    if root == "RustPilot.executeParts" and any(
            n != "RustPilot.bytes" and index[n]["module"] == "Pilot.Read" for n in graph):
        raise ValueError("Only the byte conversion may accompany the split adapter")
    # The adapter's length bound uses Eq.trans_le in a separate proof.
    # Keep Mathlib out of the executable computation and the generated model.
    if proofs and root in {"RustPilot.execute", "RustPilot.executeParts"}:
        extras = {(d, index[n]["external"][d]) for n in graph for f in fields
                  for d in index[n][f] if d not in index and index[n]["external"][d].startswith("Mathlib.")}
        if extras - {("Eq.trans_le", "Mathlib.Order.Basic")}:
            raise ValueError("Unexpected library helper in the adapter proof")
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
    for reader, decision in [("RosterReference.admit", "RosterReference.check"),
                             ("RustRoster.admit", "RustRoster.prefix_len"),
                             ("RustPilot.executeParts", "RustRoster.admit")]:
        if decision not in meanings[reader]:
            raise ValueError(f"{reader} must call {decision}")
    for theorem, endpoints in {
        "RosterReference.admit_iff": {"RosterSpec.Parts", "RosterReference.admit"},
        "RustPilot.admit_spec": {"RustRoster.admit", "RustPilot.readParts", "RustPilot.partition"},
        "RustPilot.executeParts": {"RustPilot.readParts", "RustPilot.bytes"},
        "Admission.executeParts_agrees": {"RustPilot.executeParts", "RosterReference.admit"},
        "Admission.admit_agrees": {"RustRoster.admit", "RustPilot.readParts", "RosterReference.admit"},
        "Admission.admit_typed": {"RustRoster.admit", "RosterSpec.Admits", "FlatSpec.Admissible",
                                   "FlatSpec.rosterBytes", "RustPilot.readParts"},
        "Admission.bad_lengths": {"RustRoster.admit", "RustRoster.prefix_len"},
    }.items():
        if not endpoints <= meanings[theorem]:
            raise ValueError(f"{theorem} no longer describes the intended split")
    for theorem, dependencies in {
        "Admission.executeParts_agrees": {"RustPilot.executeParts_correct", "RustPilot.packed_eq",
                                           "RustPilot.admit_spec", "RosterReference.check_iff"},
        "Admission.admit_agrees": {"RustPilot.admit_spec", "RosterReference.check_iff"},
        "Admission.admit_typed": {"Admission.admit_agrees", "RosterReference.admit_iff",
                                   "RosterReference.admit_none_iff", "FlatSpec.parts_iff"},
    }.items():
        if not dependencies <= all_names[theorem]:
            raise ValueError(f"{theorem} needs each split correctness proof")
    # The comparison must use the actual reader, caller, raw decision and
    # member bytes. The Rust theorem substitutes only its admission step.
    common = {"FlatContract.Caller.read", "RosterReference.admit", "FlatSpec.Disclosed.parse",
              "FlatSpec.checkWitness", "FlatSpec.rosterBytes", "FlatContract.RosterComparison.compareParts"}
    for endpoint, required in {
        "FlatContract.RosterComparison.checkArrays": common,
        "FlatContract.RosterComparison.fixed_iff": common | {"FlatSpec.ValidFatPointer"},
        "Admission.compare_rosters": common | {"FlatSpec.ValidFatPointer", "FlatContract.Caller.Matches",
                                                 "RustPilot.readParts", "RustRoster.admit"},
    }.items():
        if not required <= meanings[endpoint]:
            raise ValueError(f"Incomplete roster comparison in {endpoint}")
    if not {"FlatContract.RosterComparison.check_iff", "FlatSpec.roster_unique"} <= \
            all_names["FlatContract.RosterComparison.fixed_iff"]:
        raise ValueError("The fixed roster theorem must use uniqueness and the comparison rule")
    if not {"Admission.admit_agrees", "FlatContract.RosterComparison.check_iff",
            "FlatContract.RosterComparison.reject_iff"} <= all_names["Admission.compare_rosters"]:
        raise ValueError("Substitution needs admission agreement and both comparison outcomes")
    if all_names["RosterReference.admit_iff"] & all_names["RustPilot.admit_spec"]:
        raise ValueError("The region proofs must use separate byte definitions")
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
