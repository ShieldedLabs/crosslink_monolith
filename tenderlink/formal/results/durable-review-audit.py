#!/usr/bin/env python3
"""Audit every retained independent Kani property; no prover invocation."""
from collections import Counter
import hashlib
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
EXPECTED = {
    "materialize_arbitrary_intent_own_and_failures": 746,
    "vote_immutable_existing_intent_and_nil_lock": 862,
    "failure_retires_and_blocks_continuation": 833,
    "checkpoint_and_finish_error_classification": 254,
    "reachable_new_signature_and_preexisting_replay": 770,
    "reachable_failures_old_or_new_durable_image": 832,
}

def main():
    raw = (HERE / "durable-review-kani.json").read_bytes()
    doc = json.loads(raw)
    results = doc["verification_results"]
    summary = results["summary"]
    print("JSON_SHA256", hashlib.sha256(raw).hexdigest())
    print("SUMMARY", json.dumps(summary, sort_keys=True))
    assert summary["status"] == "completed"
    assert summary["total_harnesses"] == summary["executed"] == summary["successful"] == 6
    assert summary["failed"] == 0
    assert {r["harness_id"] for r in results["results"]} == set(EXPECTED)
    totals = Counter()
    assertions = unwind = 0
    for result in sorted(results["results"], key=lambda r: r["harness_id"]):
        name = result["harness_id"]
        checks = result["checks"]
        statuses = Counter(c["status"] for c in checks)
        categories = Counter(c["category"] for c in checks)
        totals.update(statuses)
        print("\nHARNESS", name)
        print("STATUS_COUNTS", dict(sorted(statuses.items())))
        print("CATEGORY_COUNTS", dict(sorted(categories.items())))
        assert result["status"] == "Success"
        assert len(checks) == EXPECTED[name], (name, len(checks))
        assert not (set(statuses) - {"Success", "Unreachable"})
        for check in checks:
            where = check.get("location", {})
            file = where.get("file", "") or ""
            category = check["category"]
            if check["status"] != "Success":
                print("NON_SUCCESS", json.dumps(check, sort_keys=True))
            # Kani also labels implicit Rust overflow/bounds checks "assertion".
            # Explicit assert! has either the normal assertion-failed description
            # or a quoted custom message; do not confuse those with implicit ones.
            explicit = (check["description"].startswith('"') or
                        check["description"].startswith("assertion failed:"))
            if file.endswith("signing-order-generated.rs") and category == "assertion" and explicit:
                assertions += 1
                print("EXPLICIT_SOURCE_ASSERTION", check["status"], where.get("line"),
                      check["function"], check["description"])
                assert check["status"] == "Success", check
            if category == "unwind":
                unwind += 1
                print("UNWIND", check["status"], check["function"], check["description"])
                assert check["status"] == "Success", check
    print("\nTOTAL_STATUS_COUNTS", dict(sorted(totals.items())))
    print("SOURCE_ASSERTION_INSTANCES", assertions)
    print("EXPLICIT_UNWIND_INSTANCES", unwind)
    assert sum(totals.values()) == 4297
    assert totals["Unreachable"] == 2
    # Cross-check the description-based classification against EVERY literal
    # assert! site in the frozen generated Rust, independently of loop counters.
    import subprocess
    frozen = subprocess.check_output([
        "git", "show", "8e1e0f584ec7e2368f1087977e8b3b3566e5acf9:"
        "tenderlink/formal/results/signing-order-generated.rs"], text=True)
    expected_sites = {str(n) for n, line in enumerate(frozen.splitlines(), 1)
                      if "assert!(" in line}
    explicit_checks = [c for r in results["results"] for c in r["checks"]
        if (c.get("location", {}).get("file", "") or "").endswith("signing-order-generated.rs")
        and c["category"] == "assertion" and
        (c["description"].startswith('"') or c["description"].startswith("assertion failed:"))]
    checked_sites = {c["location"]["line"] for c in explicit_checks}
    assert checked_sites == expected_sites, (checked_sites, expected_sites)
    assert len(explicit_checks) == 66
    assert frozen.count("#[kani::unwind(33)]") == 6
    print("ALL_EXPLICIT_ASSERTION_SITES", len(checked_sites))
    print("SIGNER_ASSERTION_INSTANCES", sum(c["function"] == "Vote::try_sign" for c in explicit_checks))
    print("HARNESS_UNWIND_33_ANNOTATIONS", 6)
    print("ALL_PROPERTY_AUDIT_PASS")

if __name__ == "__main__":
    main()
