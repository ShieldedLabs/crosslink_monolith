"""Describe selected pairs of actual tests and check each against the recorded results.

Explanations refer to the pinned test generators. The checks below constrain
outcomes and shared inputs. They do not infer a reason for rejection from a
Boolean result or a digest.
"""
from __future__ import annotations

from register import examples, rosters

TRIALS = "rosters.tsv"
TRIAL_HEADER = (
    "trial", "bitmap_policy", "caller_case", "vote_case", "proof_bytes",
    "rust_admission", "lean_comparison", "caller_statement_sha256", "submitted_statement_sha256",
    "batch_sha256", "proof_sha256", "admitted_roster_sha256",
)


def trial_line(row: dict, cases: dict[tuple[str, str], list[str]]) -> tuple[str, ...]:
    """The caller's statement and the submitted vote can have different sources."""
    caller = cases["vote", row["pins"]]
    vote = cases["vote", row["vote"]]
    return (row["name"], row["mode"], row["pins"], row["vote"], str(row["size"]),
            "admit" if row["admitted"] else "reject", "match" if row["matched"] else "reject",
            caller[4], vote[4], vote[5], row["proof"], row["roster"] or "-")


def trial_table(report: dict, data: bytes) -> bytes:
    cases = {(row[0], row[1]): row for row in examples.parse(data)}
    trials = rosters.check(report["checked"]["rosters"], cases, full=True)
    lines = [TRIAL_HEADER, *(trial_line(row, cases) for row in trials)]
    return "".join("\t".join(fields) + "\n" for fields in lines).encode("utf-8")


# Each example records its domain, label, expected result and input size.
# The size excludes the statement. Two flags compare the statement and
# input digests, respectively. These comparisons remain local to each pair.
PAIRS = [
    ("full", "Two checks on one statement", "The 1,024 signers",
     "The height 10 fixture has one 238-byte public statement. The two readers receive different evidence.",
     "The admission pilot returns the point where the remaining proof begins. "
     "The raw checker verifies all 1,024 disclosed signatures. Both checks leave the compact proof "
     "verifier’s correctness open.",
     ["IMP-05", "APP-04", "APP-12", "IMP-06", "IMP-04"],
     ("admission", "signed fixture", "135168", 445680, "Roster and reserved hints",
      "The 53,248 roster bytes and 81,920 hint bytes leave 310,512 bytes for later verification."),
     ("vote", "h10 full", "accept", 6886614, "Full disclosed vote",
      "The witness supplies the roster and one signature for each marked position."),
     True, False),
    ("quorum", "Why two signers can fall short", "Strict quorum",
     "The same three members have stakes 3, 2 and 1. Each vote carries two signatures. "
     "The rightmost bitmap bit is position zero.",
     "The vote, ordered roster and total stake stay fixed. Changing which two positions sign "
     "moves the result from exactly two thirds to strictly above it.",
     ["APP-03", "APP-06", "APP-10"],
     ("vote", "bitmap 101", "reject", 13725, "4 of 6 stake",
      "Positions 0 and 2 carry 3 + 1. Both sides of the strict test equal 12."),
     ("vote", "bitmap 011", "accept", 13725, "5 of 6 stake",
      "Positions 0 and 1 carry 3 + 2. Three times 5 exceeds twice 6."),
     False, False),
    ("last", "One marked position out of 1,024", "Last bitmap bit",
     "Only position 1,023 is marked. Each other member carries one unit of stake. "
     "Both examples use the last bit of the 128-byte bitmap.",
     "The stakes differ by one unit, so the generator rebuilds the roster commitment. "
     "The public statements differ even though the vote, bitmap and signing key stay fixed.",
     ["APP-03", "APP-02", "ENC-01"],
     ("vote", "sparse 1024 2046 (1023,)", "reject", 69342, "2,046 of 3,069 stake",
      "Three times the marked stake equals twice the total, 6,138."),
     ("vote", "sparse 1024 2047 (1023,)", "accept", 69342, "2,047 of 3,070 stake",
      "The two sides of the test are 6,141 and 6,140. Strict quorum holds."),
     False, False),
    ("root", "What if the public root changes?", "Roster commitment",
     "The generator keeps the complete three-signature witness and changes the final byte of the public root.",
     "The structural screen checks the public fields without reconstructing a roster. "
     "The raw vote checker also compares the supplied root with the commitment to the actual members.",
     ["APP-02", "APP-11", "ENC-03"],
     ("vote", "all 3", "accept", 20389, "Original statement", "The reconstructed roster commitment agrees."),
     ("vote", "wrong commitment", "reject", 20389, "Changed commitment", "Byte 237 of the statement differs."),
     False, True),
    ("keys", "Which signature belongs to each key?", "Signature placement",
     "The generator exchanges the first two signature payloads. It keeps the public statement, "
     "roster order, stakes, keys and number of signatures fixed.",
     "A marked position needs a valid signature for that position’s key and message. "
     "An unchanged bitmap and the same collection of signature bytes are insufficient.",
     ["APP-01", "SIG-02", "IMP-03"],
     ("vote", "all 3", "accept", 20389, "Original placement", "All three signatures occupy their assigned rows."),
     ("vote", "signatures exchanged", "reject", 20389, "Exchanged signatures",
      "The first and second signatures occupy each other’s rows."),
     True, False),
    ("limit", "What changes at the size limit?", "Proof length",
     "These one-member inputs share the same public statement and 132-byte prefix. "
     "The second buffer has one more padding byte.",
     "The 1 MiB limit includes the entire buffer. The generated model returns an ordinary "
     "rejection on the oversized proof. No timing or memory-cost bound follows from that decision.",
     ["IMP-05", "ENC-02", "IMP-01"],
     ("admission", "payload at byte limit", "132", 1048576, "At the limit",
      "The reader returns three regions with 1,048,444 bytes left after the prefix."),
     ("admission", "oversize proof", "reject", 1048577, "One byte over",
      "The length check rejects the input before a prefix can be returned."),
     True, False),
]


def describe(report: dict, data: bytes) -> list[dict]:
    cases = {(row[0], row[1]): row for row in examples.parse(data)}
    pairs = []
    for key, title, label, intro, meaning, questions, left, right, statement, payload in PAIRS:
        if not set(questions) <= report["packets"].keys():
            raise ValueError("Missing review questions for " + key)
        samples, rows = [], []
        for scope, name, expected, size, caption, explanation in (left, right):
            row = cases.get((scope, name))
            if not row or row[6] != expected or int(row[3]) != size or row[9] != "eligible":
                raise ValueError("Unexpected example in " + key + " for " + name)
            if key == "limit" and row[10] != expected:
                raise ValueError("Size comparison requires both direct model runs")
            parts = {"signed fixture": ["53248", "81920", "310512"],
                     "payload at byte limit": ["52", "80", "1048444"]}
            if scope == "admission" and name in parts and row[12:] != parts[name]:
                raise ValueError("Unexpected split in " + name)
            rows.append(row)
            samples.append({"scope": scope, "name": name, "caption": caption, "detail": explanation})
        if (rows[0][4] == rows[1][4]) != statement or (rows[0][5] == rows[1][5]) != payload:
            raise ValueError("Changed input relationship in " + key)
        pairs.append({"key": key, "title": title, "label": label, "intro": intro, "meaning": meaning,
                      "questions": questions, "samples": samples})
    return pairs
