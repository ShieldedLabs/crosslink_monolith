"""Attach the latest design record to a byte-checked M2 audit release."""
from __future__ import annotations

import argparse
from collections import deque
import csv
import hashlib
import json
from pathlib import Path
import re
import shutil

from . import brief, checksums
from .current import current

HERE = Path(__file__).resolve().parent
V = HERE.parent
DECISION_REV = "713c56119841058ec9100a0e610ddbe674841e3b"
STUDY_REV = "363fac5586f40de1a54e3f8c0c011609c455fbfb"
RELAY_REV = "634c9123dd647d721ba6fb524311b226ba9c5230"
ACCESS_REV = "bb8f306835d56ab703918028e5f28f6af8fca9dc"
ISSUANCE_REV = "990b277d86b17049f9dfbf7eb767eced2354c661"
PINS = {
    "compact/v5/cases/storage.sha256": "18047021cbe3c710ec40ee92efd65f794496be483446645c26da83e793f7b29d",
    "compact/v5/NONCE.md": "6cb1bf6f0588d1cd842214b0d76d0fa7b13cfcdfab8f928cab1a5f2c7c81ee08",
    "compact/storage/README.md": "febe50a8d8e4952256c5bfa82ab3d24ddc2fcf2baf725623a0693fe459d409d8",
    "compact/storage/declarations.txt": "b5a3d5e6fe96d71906f843366b5472f32098c0f12aacfbb599cc468ea9914856",
    "recursion/full/replay.txt": "3b379386a8def340babf3fd4267b499a2b37665cde35b005801d3aa4c70ec787",
    "recursion/full/declarations.txt": "56fda8252e5262765a20eec72752cac0e28430e2212c9bc0d0368f9faf3f595f",
    "recursion/full/REVIEW.md": "714e08b6677378e60e802978f7820c55f40c412c07808e8d8eb6c26429baf140",
    "recursion/full/parents.sha256": "170d625476f1a8edc3d13b273a12e7c14ecdaf43a8f5e7a750aa1671815d858a",
    "recursion/declarations.txt": "735dffd582fda33ea3b38c59931a4caa866b6b3e40467059a09e304183446dcb",
    "recursion/REVIEW.md": "a935c9f7d932cd6fa7d5e86b15bede6689988b3f297740fa2ddc6f69adc74adb",
    "compact/v5/cases/mixed.tsv": "093829291178acfc70126f586cb961691186adf29fa92388a690eed7c8102690",
    "compact/v5/replay.txt": "e6495f02cb9d75ade4d822007cd5368fa8cfcaaa36a7e50add9fa2d2fe164416",
    "compact/v5/FULL.md": "0c9ffd9e2594fe2d8e5949a570fc3f74f0c2089a1d32312752ea62bc0126e069",
    "compact/v5/declarations.txt": "13af38fc52ac2ba3fed1b2fcc6ede9fb2cb9927280b0bfd6c324ca2a2148957c",
    "compact/REVIEW.md": "1da10fa02227cd9cad5a8111b072b605f6ed0e8a78fdac40ae56da4712bfa698",
    "protocol/issued-only/README.md": "51eaf5d584915c189e0fc48ef098ea17e099ae4236f64154a5f8d6c2495a3102",
    "protocol/issued-only/source.sha256": "38654f92c90a81f7d073007544843f0700e6d50bfa3534029f2e87574631e61b",
    "protocol/issued-only/replay.txt": "4d75496cb529016fed00c7dfda71835d7ec65b30289fc5269d5ff0329e03460c",
    "protocol/issued-only/cases.tsv": "9784c5941d68b105ef2cc6d233bd5a1c55f5c5e325ebf3a3bd6a89c630d2f207",
    "protocol/issued-only/inbox.tsv": "00307cadb5fb719e3cd8e0a085828f695b0ef8c995675836848a142b8b0392b8",
    "protocol/issued-only/declarations.txt": "d3c171a47c6dd9802990e1d25e0d92c7075bd3191811d2db8334f926997c8688",
    "METAL.md": "47efd14c6a8a35628d828eb4b280f5bf12750051d61471a1af2937ddc6e5923b",
    "metal/README.md": "2821ed3f6ecb6d4e10309cc259e7642846f75edc539c23d5f5872c697e5dfbcd",
    "metal/replay.txt": "a8159104978c0ffb4b87c2bd0e5f8077707a6c58d7cc18fdb63aa51e22c54f9d",
    "metal/declarations.txt": "fc6f89a9a52b82c48d12a201dc93286d45e7874af02a817b39a6c2778b484503",
    "metal/source.sha256": "dc7323dfa81905916850dac686fbb30dff14779d2f4fce63e060bb18c3d96117",
    "metal/inputs.sha256": "ddb7a8754947635da4f9606d68a2ecff1519c5d030fb18fe2b57b3d2db7c7fc4",
    "protocol/issuance/README.md": "342e40e989c3c0e9d431e0f8637217eb1948962742c085a37f4083cdaa9d1fd0",
    "protocol/issuance/source.sha256": "e46e21d1c09188571c72d73c7242213a91450a3429c98f49c66d3be6b558cde2",
    "protocol/issuance/replay.txt": "0a4da738879679df4c1219190d09b22873a8d81ae8f5c8a4feb5fff7f4248618",
    "protocol/issuance/pairs.tsv": "e28d3ca56d2e6d8ba44aae940bd5524ba3f056788ecd45f359368c0677216b42",
    "protocol/issuance/joins.tsv": "6c5f9c98572d30a4994a2ce2d92585296fde5d3684b5c8982b8efa0fed3b1436",
    "protocol/issuance/splits.sha256": "a3bc6b250bb6b4a0409b8c033ff9cd71f1a171aceb65cf8d90d2d9d1ebbcdba8",
    "protocol/issuance/declarations.txt": "ac9c315cfad9e87cf65b5aefdac24f2d91218d323bdf8c6c0b5fa9b4d5d76cab",
    "protocol/public-access/README.md": "19a5586966619b5ba42e62668173c9cf8bc1869919aaee95328d7939352980d0",
    "protocol/public-access/source.sha256": "a82b856babc338b9a1b717676c27f100c64d40811dd97594306b3054fb8a2491",
    "protocol/public-access/replay.txt": "2cc92802831a93bb37340f09b44c4435b280df4af5a48545c6875cbf45ea95d6",
    "protocol/public-access/events.tsv": "7f0ccf5794e8f979371c5217689530cb425421490255f020dcee17d3c618792a",
    "protocol/public-access/declarations.txt": "c55e27de3712c3bc467366fd56aa060dee0f7b15fb425cc42a8f83976b856ebd",
    "protocol/relay/README.md": "8986e4bdcbdc7dbc438d086d7b7f7428215b9f2e177b8caa1127cee971edf5ac",
    "protocol/relay/source.sha256": "37a80de09269c5efa5d13144d11bf3a27c02cc9f16d0fa3fd44e474ceb66da05",
    "protocol/relay/replay.txt": "db527d9fc29bd4c99ce9aed40400658d5b294be105c78bde7ede6870f227d109",
    "protocol/relay/cases.txt": "e972409815d657fb16a89ebf97fa5a15f029b039875165ec8065d88abe7e3d5a",
    "protocol/FlatProtocol.lean": "28ac68fb3b0a7f4f3bc1de00050f0e2b61f933f44217c20bf30398289492e344",
    "protocol/REVIEW.md": "c3a889b419626de40fe08c075dfcacd80ce1e7b4f7ec926ea8c3a8fab68d0ca5",
    "profiles/SUITES.md": "b81d781da55b199d17e5d5628681824d6487885aadb3d30ac05cd5f2504b5374",
    "protocol/feasibility/README.md": "ad4f9bc28f72886507b93713db80b7a40d81c67cacd46a82fdb5e1a15ebf9fc9",
    "protocol/feasibility/source.sha256": "0a2de735ad90ec280f44a2f61c32bc37e26002742d187828d00584aa01fd4880",
}
# These are *review* prerequisites. The second graph comes directly from Lean.
ORDER = [
    ("Proof format", [], ["PRO-01", "SEC-05", "ENC-01"]),
    ("Vote and roster", [], ["APP-01", "APP-02", "APP-03", "SEC-06", "SEC-07"]),
    ("Signature rows", [2], ["HASH-03", "HASH-04", "HASH-08", "SIG-02"]),
    ("Transcript", [1, 2], ["PRO-01", "ENC-02", "SEC-05"]),
    ("Constraints", [3], ["APP-04", "HASH-06", "HASH-07", "SEC-09"]),
    ("Commitment checks", [4, 5], ["SEC-03", "SEC-04", "SEC-05"]),
    ("Completeness", [4, 5, 6], ["SEC-01", "THR-08"]),
    ("Honest attribution", [2, 5, 6],
     ["SEC-02", "SEC-03", "SEC-04", "THR-03", "THR-05", "THR-07", "THR-10", "THR-11",
      "THR-12", "THR-13", "TRUST-02"]),
    ("Verifier agreement", [1, 4, 6], ["IMP-04", "THR-05", "TRUST-01"]),
]

# The original release still contains its proposed brief. Keep clarifications
# keyed by a primary question so a reordered brief cannot change the decision.
CLARIFICATIONS = {
    "SEC-07": "The aggregator may choose the bitmap, including after receiving more signatures. Verify exactly that subset. Count each in-range position once. The proof must cover the actual choice.",
    "SEC-02": "Prevent false attribution to any honest signer, including on forwarded votes. Extraction is an optional proof technique. The earlier issuedOnly study models one such approach. Verifiers never require receipts or signatures.",
    "SEC-08": "Allow signing requests until submission. Check each selected signature against the exact vote and its own full verification key. Signing logs, key usage policies and signer intent belong to external analysis.",
    "SEC-01": "Require perfect completeness, including successful generation. Cover soundness, aggregate unforgeability and statement binding for both classical and quantum adversaries over the system’s lifetime. The chain supplies the authoritative roster. Compromise and finality are outside proof verification.",
}

# Short summaries of the accepted application contract. These describe the
# decisions recorded in profiles/SUITES.md, independently of formal status.
NOTES = {
    "SEC-01": "Perfect completeness. Every valid input must produce an accepted certificate. The finite nonce search still needs a guarantee.",
    "SEC-02": "Require soundness and aggregate unforgeability for every selected signer. A forwarded proof gets the same checks. The verifier needs no provenance. Extraction is optional.",
    "SEC-03": "Account for classical programs, their prior information, queries and repeated attempts across the system’s lifetime.",
    "SEC-04": "Cover quantum adversaries separately. They can evaluate public hashes in superposition. Proof submissions and real signing requests remain classical.",
    "SEC-05": "Bind one proof to the exact public statement, including the signer bitmap. The caller fixes the permitted configuration.",
    "SEC-06": "The chain supplies the authoritative roster. The proof covers valid signatures and quorum. Key compromise, intent and finality belong to the separate chain analysis.",
    "SEC-07": "The aggregator can choose a qualifying subset. Count each marked position exactly once under a distinct roster key.",
    "SEC-08": "Allow further signing requests until submission. Check the final bitmap. The verifier takes no signing log.",
    "SEC-09": "Bind every signature to the same canonical vote and its full verification key. Signing history is an external assumption.",
    "PRO-01": "Use a single canonical encoding. Reject proofs over 1 MiB from their length and reject unconsumed bytes.",
    "IMP-04": "Prove that independent Lean and portable Rust terminate and agree with the specification on every supported input, including malformed bytes.",
    "TRUST-01": "Use the official Lean kernel for final replay. Document Charon, Aeneas, compiler and hardware assumptions, and verify accelerated paths separately.",
    "TRUST-02": "State the adversary’s and extractor’s resources in each model, including prior information and access to public hashes.",
}


def graph(packets: dict, data: dict) -> dict:
    """Collapse each path at the next question's primary declaration.

    All direct local type, definition and proof references participate.
    Traversal through another primary is a transitive link in the diagram.
    """
    pos = {item[0]: i for i, item in enumerate(data["names"])}
    primary = {pos[p["roots"][0]]: key for key, p in packets.items()}
    if len(pos) != len(data["names"]) or len(pos) != len(data["edges"]):
        raise ValueError("Invalid Lean declaration index")
    if len(primary) != len(packets):
        raise ValueError("Two questions use the same primary declaration")
    links = {}
    for start, code in primary.items():
        seen, todo = {start}, deque([start])
        parents = set()
        while todo:
            for group in data["edges"][todo.popleft()]:
                for i in group:
                    if type(i) is not int or not 0 <= i < len(data["names"]):
                        raise ValueError("Invalid Lean dependency")
                    if i in seen:
                        continue
                    seen.add(i)
                    if i in primary:
                        parents.add(primary[i])
                    else:
                        todo.append(i)
        links[code] = sorted(parents)
    remaining = set(links)
    while remaining:
        layer = {k for k in remaining if remaining.isdisjoint(links[k])}
        if not layer:
            raise ValueError("Cycle among primary declarations")
        remaining -= layer
    return links


LINK = re.compile(r"\[([^\]]+)\]\(([^)]+)\)")


def lean_links(text: str) -> list[list[str]]:
    """Resolve the local source references from the design text."""
    links = []
    for label, target in LINK.findall(text):
        name, _, lines = target.partition("#")
        if not re.fullmatch(r"(?:\.\./\.\./formal/|issued-only/)?[A-Za-z0-9]+\.lean", name):
            raise ValueError("Expected local Lean reference " + name)
        path = (V / "protocol" / name).resolve()
        n = len(path.read_text().splitlines())
        if lines:
            bounds = re.fullmatch(r"L(\d+)(?:-L(\d+))?", lines)
            if not bounds or not 1 <= int(bounds[1]) <= int(bounds[2] or bounds[1]) <= n:
                raise ValueError("Check the line reference " + target)
        links.append([label, str(path.relative_to(V.parent)) + ("#" + lines if lines else "")])
    return links


def coverage(path: Path) -> dict[str, int]:
    """The diagram groups the h10 fixture into eight blocks in roster order."""
    with path.open() as f:
        rows = [r for r in csv.DictReader(f, delimiter="\t") if r["fixture"] == "h10"]
    if len(rows) != 1:
        raise ValueError("Missing or duplicate h10 coverage example")
    row = rows[0]
    sizes = {key: int(row[key]) for key in ("a", "b", "overlap", "union")}
    n = sizes["union"]
    if (n != 1024 or n != int(row["seats"]) or sizes["a"] != sizes["b"]
            or sizes["a"] * 8 != n * 7 or sizes["a"] + sizes["b"] - sizes["overlap"] != n):
        raise ValueError("Inconsistent coverage example")
    return sizes


# The historical issuedOnly study remains separate from current requirements.
# Each link is checked just like the entries in the main design record.
UPDATES = {
    "SEC-02": ("The experiment must establish the earlier honest call independently of submission.",
               "FlatPrior.lean#L83-L152"),
    "SEC-03": ("In the inbox model every public pair consumes advice and storage. Even a "
               "failed service call costs a proving query. Actual work bounds remain open.",
               "FlatIssuedInbox.lean#L111-L136"),
    "SEC-04": ("Equal public outputs do not establish equal joint laws. Justify access to "
               "side information in each experiment without assuming quantum states can be copied.",
               "FlatIssuedInbox.lean#L21-L48"),
    "TRUST-02": ("The one-call model covers arbitrary initial bytes and all service outcomes. "
                 "The model still needs an argument for real-world access and cost.",
                 "FlatIssuedInbox.lean#L167-L265"),
    "THR-03": ("Prior copies carry separate risks for an incorrect roster or missing vote action.",
               "FlatIssuedRecord.lean#L43-L128"),
    "THR-05": ("Under total correspondence, both verifiers inherit the revised extraction duty. "
               "Neither verifier receives a history.", "FlatIssuedExecution.lean#L44-L101"),
    "THR-07": ("Charging an earlier pair once requires a bound covering every use of it.",
               "FlatIssuedLifetime.lean#L71-L119"),
    "THR-10": ("This theorem assumes the original strict goal. The current rule exempts only an "
               "independently established earlier honest issuance of the exact pair.",
               "FlatIssuedExample.lean#L105-L155"),
    "THR-11": ("Fresh submissions require an opening. An earlier pair needs evidence about "
               "the original call and its signing history.", "FlatIssuedAuthority.lean#L85-L144"),
    "THR-12": ("Both observations now include the risks from prior issuances.",
               "FlatIssuedTransfer.lean#L72-L101"),
    "THR-13": ("Any exemption used by a simulation must already be justified in the actual history.",
               "FlatIssuedTransfer.lean#L20-L70"),
}


# Group the complete output of the current Lean review script. Each heading
# below is a reading aid. It does not create or approve an M2 audit packet.
READING = {
    "M3-08": ("Current goal", "Which obligations change when someone forwards a certificate?",
              "Only the duty to supply a new witness changes. Perfect completeness, truth of the "
              "statement and binding still cover every certificate in both adversary models.",
              "Secure ProtocolGoals CandidateGoals Profile candidate_iff of_strict v4_truth "
              "duty failure_iff without_opening exact_bytes empty_history"),
    "SEC-02": ("Earlier issuance", "What establishes that an honest prover issued this exact pair?",
               "The experiment fixes the earlier calls before submission. Each credited statement and "
               "proof must come from a successful call with its own valid input.",
               "Setup.Faithful Setup.origin Setup Setup.first Setup.original Setup.calls Setup.required "
               "listed_iff receipt_iff unchanged no_credit"),
    "THR-10": ("Copies", "Can identical bytes have different histories?",
               "An honest call, a private call and an inbox copy can all give Bob the same bytes. "
               "An unknown copy remains in scope. In the restricted experiment with a reader "
               "given only the public pair, covering every accepted input would require a single "
               "reader capable of opening all of them within the allowed error. No such reader is supplied.",
               "Example.rule Example.public_same Example.draw Example.faithful "
               "redaction rejected match_iff decision prefix_iff "
               "Inbox.all_accepted Inbox.public_requirement Inbox.forward"),
    "SEC-04": ("Equal joint laws", "When do both rules demand the same overall guarantee?",
               "Each input must have an affordable counterpart for the same program without "
               "credited history. For every extractor, the distribution of public outputs and "
               "openings together must match. Then the uncredited case forces the strict bound "
               "on both. The theorem works in either model. Applying it to quantum side information "
               "requires justifying both experiments without copying a quantum state.",
               "copies_iff CopiesInScope Inbox.equivalent Inbox.same_pair Inbox.copies "
               "Inbox.Access Inbox.game Inbox.service_only"),
    "SEC-03": ("Advice costs", "Which inputs and service calls does the budget cover?",
               "The example counts the statement, proof and one tag byte as advice and storage. "
               "It charges a query even on failure. The tag lives only in the experiment. "
               "A real implementation must justify all additional work and side information.",
               "Inbox.charged Inbox.failure Inbox.fits_all Inbox.payload Inbox.meter Inbox.charge"),
    "TRUST-02": ("Service access", "What can the program and extractor actually observe?",
                 "A pair can arrive as initial information or as the result of an actual service "
                 "call. The experiment records the difference. In this model neither program sees "
                 "the source marker or the private service argument.",
                 "Inbox.faithful Inbox.invoke Inbox.preload Inbox.setup Inbox.Item Inbox.log "
                 "Inbox.logged Inbox.uncredited Inbox.fromCall Inbox.received"),
    "THR-03": ("Prior risks", "Who accounts for the roster and signatures on an earlier issuance?",
               "Check the original input against the authoritative roster and the earlier signing "
               "record. Crediting the pair leaves both obligations in place.",
               "Setup.account Setup.Used Setup.used Setup.EarlierRoster Setup.EarlierSignature "
               "Setup.preserve Errors"),
    "THR-11": ("Submission", "What does acceptance tell the caller about this vote?",
               "Trace the conditions for recovering an opening on the actual accepted submission. "
               "Check the separate assumptions needed to infer which keys signed.",
               "events frequent Authorisation Authorisation.knowledge Authorisation.secure "
               "Authorisation.fresh Authorisation.unattested"),
    "THR-07": ("Repeated use", "What happens when an earlier proof is forwarded many times?",
               "A bound charged once for a prior pair must cover every use of it. Each other "
               "submission carries a separate charge, even when submissions are correlated.",
               "lifetime composed Unexplained"),
    "THR-12": ("Two votes", "What follows from two separately accepted votes?",
               "Both votes need the same authoritative roster and a joint bound on compromised keys. "
               "This statement concerns two observations of flat proofs.",
               "pair"),
    "THR-13": ("Simulation", "Can a simulation credit a pair absent from the actual history?",
               "Check the direction of history inclusion. A simulated exemption must already be "
               "justified in the experiment that the result will cover.",
               "Preserves transfer"),
    "THR-05": ("Verifier agreement", "Do the Lean and Rust verifiers have the same obligations?",
               "Both implementations must agree with the specified verifier on all inputs. "
               "That premise remains open. Neither verifier takes an issuance log.",
               "same_goals MachineGoals goals_iff missing_iff machine_duty"),
}


def issued_statements(study: Path) -> dict:
    """Pair each official print/check with its exact text in the pinned output."""
    script = (study / "IssuedAudit.lean").read_text()
    commands = re.findall(r"^#(print|check) FlatIssued[.]([.\w]+)$", script, re.M)
    report = (study / "declarations.txt").read_text()
    headers = list(re.finditer(r"^(?:(structure|def) )?FlatIssued[.]([.\w]+)(?=\s)", report, re.M))
    if commands != [("print" if h[1] else "check", h[2]) for h in headers]:
        raise ValueError("Lean review script and printed statements differ")
    index = {}
    for i, start in enumerate(headers):
        end = headers[i + 1].start() if i + 1 < len(headers) else len(report)
        name = start[2]
        if name in index:
            raise ValueError("Duplicate Lean review statement")
        line = 1 + report.count("\n", 0, start.start())
        text = report[start.start():end].removesuffix("\n")
        index[name] = {"name": name, "kind": start[1] or "theorem", "line": line, "text": text}
    order = [key for _, _, _, names in READING.values() for key in names.split()]
    if len(order) != len(index) or set(order) != index.keys() or READING.keys() != UPDATES.keys() | {"M3-08"}:
        raise ValueError("Check the coverage of the M3-08 statement guide")
    return {code: {"title": title, "question": question, "detail": detail,
                   "items": [index[key] for key in names.split()]}
            for code, (title, question, detail, names) in READING.items()}


def issued_cases(path: Path) -> dict:
    """Read the independently compared decisions. Never infer a verdict from a label."""
    fixtures = {"s1", "s2", "s8", "s32", "s256", "sparse", "h10", "h11"}
    earlier = {"exact", "duplicate", "earlier", "miss-then-hit"}
    rejected = {"rejected-exact", "rejected-absent"}
    fresh = {"absent", "import", "private", "submission", "failed", "future", "version",
             "profile", "suite", "parameters", "vote", "seats", "bitmap", "root",
             "short-statement", "long-statement", "proof-first", "proof-middle", "proof-last",
             "short-proof", "long-proof", "split-across-records"}
    per_fixture = {name: {} for name in fixtures}
    with path.open() as f:
        reader = csv.DictReader(f, delimiter="\t")
        if reader.fieldnames != ["fixture", "case", "duty"]:
            raise ValueError("Unexpected extraction table")
        for row in reader:
            name, case, duty = row["fixture"], row["case"], row["duty"]
            if (None in row or name not in fixtures or case in per_fixture[name]
                    or case not in earlier | rejected | fresh):
                raise ValueError("Unknown or duplicate extraction case")
            per_fixture[name][case] = duty
    for results in per_fixture.values():
        for group, duty in [(earlier, "prior"), (rejected, "reject"), (fresh, "extract")]:
            if {k for k, v in results.items() if v == duty} != group:
                raise ValueError("Missing or inconsistent extraction decision")
    return {"total": sum(len(r) for r in per_fixture.values()), "cases": per_fixture["h10"]}


def inbox_cases(path: Path) -> int:
    """Check the full counter table, including failed calls and the byte cap."""
    fixtures = {"s1", "s2", "s8", "s32", "s256", "sparse", "h10", "h11"}
    boundary = {"absent": 1, "empty": 1, "proof-1048576": 1048815, "proof-1048577": 1048816}
    expected = {(name, route, schedule) for name in fixtures | set(boundary)
                for route in ("preload", "call") for schedule in ("base", "work")}
    fields = "fixture path schedule steps storage_bits advice_bits hash_queries signing_queries " \
             "proving_queries gates qubits coherent_hash_queries"
    with path.open() as f:
        rows = csv.reader(f, delimiter="\t")
        if next(rows, []) != fields.split():
            raise ValueError("Unexpected inbox accounting columns")
        results = {}
        for row in rows:
            key = tuple(row[:3])
            if (len(row) != 12 or key not in expected or key in results
                    or not all(n.isascii() and n.isdigit() for n in row[3:])):
                raise ValueError("Invalid or duplicate inbox calculation")
            results[key] = list(map(int, row[3:]))
    if set(results) != expected:
        raise ValueError("Missing inbox calculation")
    for name, route, schedule in expected:
        size = results[name, "preload", "base"][0] - 1
        if ((name in boundary and size != boundary[name])
                or (name in fixtures and not 239 < size <= 1048815)):
            raise ValueError("Wrong inbox byte count")
        called = int(route == "call")
        base = [size + 1, 8 * size, 8 * size, 0, 0, called, 0, 0, 0]
        work = [29, 31, 37, 41, 43, 47, 53, 59, 61]
        service = [2, 3, 5, 7, 11, 13, 17, 19, 23]
        if schedule == "work":
            base = [a + b + called * c for a, b, c in zip(base, work, service, strict=True)]
        if results[name, route, schedule] != base:
            raise ValueError("Inconsistent inbox cost")
    return len(results)


def issued_review(root: Path) -> dict:
    """Verify all statement sources and the public routing table before rendering."""
    study = root / "protocol/issued-only"
    manifest = (study / "source.sha256").read_text().splitlines()
    seen = set()
    for line in manifest:
        match = re.fullmatch(r"([a-f0-9]{64})  ([A-Za-z0-9_-]+[.][A-Za-z0-9]+)", line)
        if not match or match[2] in seen:
            raise ValueError("Invalid issuedOnly source list")
        path = study / match[2]
        if path.is_symlink() or hashlib.sha256(path.read_bytes()).hexdigest() != match[1]:
            raise ValueError("Check issuedOnly source " + match[2])
        seen.add(match[2])
    modules = {f.stem for f in study.glob("Flat*.lean")}
    counts = {}
    for line in (study / "declarations.txt").read_text().splitlines():
        head = re.fullmatch(r"(Flat[A-Za-z]+) checked ([1-9][0-9]*) declarations", line)
        if head and head[1] in modules:
            if head[1] in counts:
                raise ValueError("Duplicate issuedOnly module")
            counts[head[1]] = int(head[2])
    if (not modules or counts.keys() != modules
            or not {name + ".lean" for name in modules} <= seen):
        raise ValueError("Unaccounted issuedOnly module")
    result = issued_cases(study / "cases.tsv")
    result["accounting"] = inbox_cases(study / "inbox.tsv")
    result["declarations"] = sum(counts.values())
    result["guide"] = issued_statements(study)
    result["printedHash"] = PINS["protocol/issued-only/declarations.txt"]
    result["updates"] = {
        code: [note, lean_links(f"[source](issued-only/{path})")[0][1]]
        for code, (note, path) in UPDATES.items()
    }
    return result


def records(report: dict, data: dict) -> dict:
    for path, digest in PINS.items():
        if hashlib.sha256((V / path).read_bytes()).hexdigest() != digest:
            raise ValueError("Update the decision record and its pinned source for " + path)
    packets = report["packets"]
    if data["decisions"] != brief.decisions(report):
        raise ValueError("The original M2 brief and release must agree")
    agreed = []
    for decision in data["decisions"]:
        matched = set(decision["codes"]) & CLARIFICATIONS.keys()
        if len(matched) > 1:
            raise ValueError("Conflicting design summaries")
        agreed.append(CLARIFICATIONS[matched.pop()] if matched else decision["recommendation"])
    text = (V / "protocol/REVIEW.md").read_text()
    suites = (V / "profiles/SUITES.md").read_text()
    if ("M2 design accepted on 2026-12-20" not in suites
            or "M3-01 through M3-09 are agreed design requirements as of 2026-12-21" not in text
            or not NOTES.keys() <= packets.keys() or len(data["decisions"]) != 8):
        raise ValueError("Check the design decision records")
    rules = {}
    rows = [(i, row) for i, row in enumerate(text.splitlines(), 1) if row.startswith("| M3-")]
    for number, ((line, row), (title, parents, related)) in enumerate(zip(rows, ORDER, strict=True), 1):
        code, decision, evidence, remaining = (s.strip() for s in row.strip("|").split(" | "))
        ids = [f"M3-{n:02}" for n in parents]
        if (code != f"M3-{number:02}" or not decision.startswith("**Revised with SEC-02.** " if number == 8 else "**Agreed.** ")
                or not set(ids) <= rules.keys() or not set(related) <= packets.keys()):
            raise ValueError("Inconsistent protocol decision " + code)
        rules[code] = {
            "title": title, "parents": ids, "related": related, "line": line,
            "decision": decision.split("** ", 1)[1],
            "evidence": LINK.sub(r"\1", evidence),
            "remaining": LINK.sub(r"\1", remaining),
            "sources": {"evidence": lean_links(evidence), "remaining": lean_links(remaining)},
        }
    issued = issued_review(V)
    if ("issuedOnly" not in rules["M3-08"]["decision"] or "issuedOnly" not in suites
            or not UPDATES.keys() <= packets.keys()):
        raise ValueError("Check the M3-08 update")
    review = current(packets)
    notes = {**NOTES, **{key: row["text"] for key, row in review["updates"].items()}}
    return {"revision": DECISION_REV, "current": review, "issued": issued, "study": STUDY_REV, "relay": RELAY_REV,
            "access": ACCESS_REV, "issuance": ISSUANCE_REV,
            "coverage": coverage(V / "protocol/issuance/joins.tsv"), "agreed": agreed,
            "protocol": rules, "notes": notes,
            "requirements": graph(packets, data)}


def check_reverse(out: Path, packets: dict, expected: dict) -> None:
    """Walk reverse references from the term chunks, without names.json."""
    used_by = {}
    for path in sorted((out / "terms").glob("*.json")):
        for term in json.loads(path.read_bytes()):
            if term["name"] in used_by:
                raise ValueError("Duplicate Lean term " + term["name"])
            used_by[term["name"]] = term["usedBy"]
    roots = {p["roots"][0]: key for key, p in packets.items()}
    found = {key: set() for key in packets}
    for name, code in roots.items():
        pending, seen = [name], {name}
        while pending:
            for target in used_by[pending.pop()]:
                if target in seen:
                    continue
                seen.add(target)
                if target in roots:
                    found[roots[target]].add(code)
                else:
                    pending.append(target)
    if {code: sorted(row) for code, row in found.items()} != expected:
        raise ValueError("Dependency graph does not match the reverse term references")


def attach(out: Path) -> None:
    report = json.loads((out / "register.json").read_bytes())
    data = json.loads((out / "names.json").read_bytes())
    progress = records(report, data)
    check_reverse(out, report["packets"], progress["requirements"])
    raw = json.dumps(progress, ensure_ascii=False, separators=(",", ":")).encode()
    page = out / "index.html"
    text = page.read_text()
    if "progress-sha256" in text:
        raise ValueError("Expected an unsealed progress file")
    (out / "progress.json").write_bytes(raw)
    page.write_text(text.replace("</head>", '  <meta name="progress-sha256" content="' +
                                 hashlib.sha256(raw).hexdigest() + '">\n</head>'))


def refresh(base: Path, out: Path) -> None:
    """Keep the historical audit, worksheets, names, terms and manual intact."""
    from . import reproduce
    from .render import seal_page
    from .validate import check_page
    record = reproduce.parse_record((V / "RESULTS.md").read_text())
    reproduce.verify_files(base, record)
    if (V / "register/register.json").read_bytes() != (base / "register.json").read_bytes():
        raise ValueError("The local register has changed since the M2 release")
    if out.resolve().is_relative_to(base.resolve()):
        raise ValueError("Write into a new directory outside the release")
    shutil.copytree(base, out)
    shutil.copyfile(base / checksums.FILE, out / "m2-checksums.txt")
    for file in ("index.html", "review.css", "review.js", "graph.js"):
        shutil.copyfile(HERE / file, out / file)
    seal_page(out, record["review"])
    attach(out)
    check_page(out)
    # Check every unchanged artifact, including the register, worksheets,
    # term chunks and downloadable copy, against the authenticated input.
    for path in base.rglob("*"):
        rel = path.relative_to(base)
        if path.is_file() and str(rel) not in {"index.html", "review.css", "review.js", checksums.FILE}:
            if path.read_bytes() != (out / rel).read_bytes():
                raise ValueError("Changed audit artifact " + str(rel))
    (out / checksums.FILE).write_bytes(checksums.catalogue(out))
    print("Review browser SHA-256", checksums.verify(out))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("base", type=Path, help="Original M2 verification directory")
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    refresh(args.base, args.out)
