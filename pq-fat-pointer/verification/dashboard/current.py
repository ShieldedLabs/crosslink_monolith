"""Current requirements layered on the original, immutable Lean audit packets."""
from __future__ import annotations

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# These edges describe review order. Never mix them with Lean import edges.
RECURSION = [
    ("Separate quorums", []),
    ("Two flat proofs", [1]),
    ("Attribution", [1]),
    ("Forwarding", [3]),
    ("Completeness", [2]),
    ("Private rosters", [2]),
    ("Security goals", [3, 4, 5]),
    ("Public binding", [2, 6]),
    ("Full child checks", [8]),
    ("Merkle paths", [9]),
    ("Row equations", [10]),
    ("Batching", [11]),
    ("Size bounds", [5, 6, 9]),
    ("Evidence", [7, 12, 13]),
]


def current(packets: dict) -> dict:
    updates, recursive, bookmarks = {}, {}, {}
    for line, text in enumerate((ROOT / "compact/REVIEW.md").read_text().splitlines(), 1):
        if m := re.fullmatch(r"\| ([A-Z]+-\d+) \| (.+) \|", text):
            code = m[1]
            if code not in packets or code in updates or not m[2].strip():
                raise ValueError(f"Check compact review {code}")
            updates[code] = {"line": line, "text": m[2]}
    required = {f"{prefix}-{i:02}" for prefix, ids in [
        ("APP", [11]), ("ENC", range(1, 4)), ("HASH", range(1, 9)),
        ("SIG", range(1, 5)), ("IMP", [1, 2, 3, 5]), ("THR", range(1, 9))] for i in ids}
    if updates.keys() != required:
        raise ValueError("Check the compact verifier design list")
    source = (ROOT / "recursion/REVIEW.md").read_text()
    statements = (ROOT / "recursion/declarations.txt").read_text().splitlines()
    for n, (title, parents) in enumerate(RECURSION, 1):
        code = f"REC-{n:02}"
        rows = re.findall(r"^\| \[" + code + r"\]\(declarations.txt#L(\d+)\) \| (.+?) \|", source, re.M)
        if len(rows) != 1 or not statements[int(rows[0][0]) - 1].startswith('"' + code + "  "):
            raise ValueError(f"Review {code} declaration link")
        anchor, decision = rows[0]
        if n < 8:
            if not decision.startswith(("**Agreed.** ", "**Revised.** ")):
                raise ValueError(f"Check owner decision {code}")
            decision = decision.split("** ", 1)[1]
        else:
            decision, = re.findall(r"^\* \*\*" + code + r"\.\*\* (.+)$", source, re.M)
        recursive[code] = {"title": title, "parents": [f"REC-{p:02}" for p in parents],
                           "decision": decision, "anchor": f"L{anchor}"}
    if ("complete roster" not in recursive["REC-06"]["decision"]
            or "two full-size" not in recursive["REC-13"]["decision"]
            or "exactly two" not in recursive["REC-02"]["decision"]):
        raise ValueError("Incorrect recursion scope")
    # Keep the new proof obligations separate from the partial merge.
    full = (ROOT / "recursion/full/declarations.txt").read_text().splitlines()
    models = (ROOT / "recursion/full/REVIEW.md").read_text()
    for code, anchor, question in re.findall(
            r"^\| \[(REC-\d+)\]\(declarations\.txt#L(\d+)\) \| (.+?) \|", models, re.M):
        if (code not in recursive or not 0 < int(anchor) <= len(full)
                or not full[int(anchor)-1].startswith('"' + code + "  ")):
            raise ValueError(f"Review full model link for {code}")
        recursive[code].setdefault("models", []).append(
            {"anchor": f"L{anchor}", "question": question})
    if {code for code, row in recursive.items() if row.get("models")} != {"REC-10", "REC-11", "REC-12"}:
        raise ValueError("Missing full model questions")
    anchors = [item["anchor"] for row in recursive.values() for item in row.get("models", [])]
    headers = [f"L{i}" for i, line in enumerate(full, 1) if re.match(r'^"REC-\d+  ', line)]
    if len(headers) != 12 or sorted(anchors) != sorted(headers):
        raise ValueError("Each checked full-parent topic needs exactly one review link")
    full_counts = re.findall(r"^(\w+) checked (\d+) declarations$", "\n".join(full), re.M)
    if (set(dict(full_counts)) != {"Wiring", "FullStaging", "FullTensor", "FullPacked",
                                  "FullCorrelation", "FullPackOp", "FullProjection",
                                  "FullTranslation", "FullAlign", "FullTopWeights", "FullSplit", "FullEmission"}
            or len(dict(full_counts)) != len(full_counts)):
        raise ValueError("Check the full model module list")
    for row in (ROOT / "metal/README.md").read_text().splitlines():
        if not row.startswith('| <a id="m7-'):
            continue
        name, evidence, question, status = row[2:-2].split(" | ")
        code, title = re.search(r"\[(M7-\d+)\]\(.+?\) · (.+)", name).groups()
        anchor, = re.findall(r"declarations\.txt#(L\d+-L\d+)", evidence)
        if code != f"M7-{len(bookmarks)+1:02}" or not status.startswith("Pending"):
            raise ValueError("Review the Metal bookmark list")
        bookmarks[code] = {"title": title, "anchor": anchor,
                           "question": re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", question)}
    if len(bookmarks) != 7:
        raise ValueError("Seven Metal reviews expected")
    counts = re.findall(r"^([\w.]+) checked (\d+) declarations$",
                        (ROOT / "compact/v5/declarations.txt").read_text(), re.M)
    required = {"FullPair", "FullParent", "TapeCursor", "TapeScalar", "TapeDigest", "TapeOod",
                "TapeSchedule", "TapeSponge", "TapeBuffer", "TapeBufferReader",
                "PhysicalTape", "PhysicalRoute", "PhysicalChecks", "PhysicalKernel",
                "RustGeometry", "ReaderGeometry", "PositionBits", "ReaderPositions", "PositionRoute",
                "GeometryKernel", "RustLevel", "ReaderLevel", "LevelPlan", "RustIntro",
                "IntroPlan", "IntroRoute", "RustPhase", "PhasePlan", "PhaseRoute", "PhaseAdapter",
                "Controller", "CompositeKernel", "RelayTape",
                "RustOuter", "RustBinding", "NativeSchedule", "RustDecode", "TwoPass", "PathLink",
                "RustWhirConfig.Funs", "RustWhirTable", "ReaderWhirConfig", "ReplayBinding",
                "RustNonce.Types", "RustNonce.Funs", "ReaderNonceWindow", "ReaderNonceGrind",
                "ReaderTranscript", "ReaderDigest", "ReaderBatch", "ReaderSamples", "ReaderBack",
                "ReadCompare", "ReadBinding", "ReadLayout", "ReadCapture", "ReadLogs",
                "MerklePull", "MerkleFrontier", "MerkleParents", "MerkleWindow", "MerkleLoop",
                "FrontReader", "FrontOod",
                "RosterTree", "RustRoster", "StandardMix",
                "StandardBlock", "StandardRoster", "StandardParts", "StandardChunk", "StandardTree"}
    if not required <= dict(counts).keys() or len(dict(counts)) != len(counts):
        raise ValueError("Check the v5 module list")
    printed = (ROOT / "compact/v5/declarations.txt").read_text().splitlines()
    anchors = {}
    for name, prefix in {"pair": "structure Compact.Pair.Public ",
                         "parent": "def Compact.Parent.profile ",
                         "roster": "structure Compact.Portable.Tree.HashLaws ",
                         "digest": "Compact.Portable.Standard.hash_laws ",
                         "seed": "Compact.Portable.Standard.statement_hash ",
                         "cursor": "Compact.Portable.TapeCursor.framing ",
                         "scalar": "Compact.Portable.TapeScalar.exact_read ",
                         "root": "Compact.Portable.TapeDigest.read_root ",
                         "opening": "Compact.Portable.TapeOod.replay_prefix ",
                         "schedule": "Compact.Portable.TapeSchedule.kernel_agreement ",
                         "sponge": "Compact.Portable.TapeSponge.squeeze_exact ",
                         "buffer": "Compact.Portable.TapeBufferReader.begin_exact ",
                         "nonce": "Compact.Portable.TapeBufferReader.nonce_slot ",
                         "physical": "Compact.Portable.PhysicalKernel.kernel_agreement ",
                         "geometry": "Compact.Portable.ReaderGeometry.shape_exact ",
                         "controls": "Compact.Portable.CompositeKernel.kernel_agreement ",
                         "childReplay": "Compact.Pair.Relay.exact_events ",
                         "orderedClaim": "Compact.Pair.Relay.claim ",
                         "twoPass": "Compact.Portable.NativeSchedule.kernel_agreement ",
                         "pathLink": "Compact.Portable.PathLink.check_eq ",
                         "nonceCheck": "Compact.Portable.ReaderNonce.checked17_window ",
                         "initialRead": "Compact.Portable.FrontReader.first_exact ",
                         "scalarBatch": "Compact.Portable.ReaderTranscript.scalars_window ",
                         "sampleBatch": "Compact.Portable.ReaderTranscript.samples_window ",
                         "merkleLevel": "Compact.Portable.ReaderMerkle.supported_parents ",
                         "readComparison": "Compact.Portable.ReadStore.comparison ",
                         "storedPremises": "Compact.Portable.ReadStore.bound ",
                         "contracts": "structure Compact.Portable.Laws "}.items():
        index, = [n for n, line in enumerate(printed, 1) if line.startswith(prefix)]
        anchors[name] = f"L{index}"
    cases = (ROOT / "compact/v5/cases/mixed.tsv").read_text().splitlines()
    labels = [case.split("\t", 1)[0] for case in cases]
    if (len(set(labels)) != len(cases) or "valid\ttrue" not in cases or
            any(not re.fullmatch(r"[A-Za-z0-9-]+\t(false|true)", case) for case in cases)):
        raise ValueError("Check the compact decision transcript")
    storage = (ROOT / "compact/storage/declarations.txt").read_text().splitlines()
    name = "FatPointer.HashRounds.Projected.late_eq "
    anchor, = [n for n, row in enumerate(storage, 1) if row.startswith(name)]
    if storage[0] != "Projected checked 197 declarations":
        raise ValueError("Check the projected storage model")
    return dict(storageAnchor=f"L{anchor}", updates=updates, recursion=recursive, metal=bookmarks,
                cases=len(cases), accepted=sum(case.endswith("\ttrue") for case in cases),
                fullDeclarations=sum(int(n) for _, n in full_counts),
                modules=len(counts), declarations=sum(int(n) for _, n in counts), anchors=anchors)
