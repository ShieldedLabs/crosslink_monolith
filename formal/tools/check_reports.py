"""Check that every integrated property has a complete report for this checkout."""

import argparse
from collections import Counter
import json
from pathlib import Path
import sys

import verify


def check_reports(properties, reports_dir, head, digest, tier="all"):
    """Return per-property problems; an empty list means the baseline is complete."""
    results = {}
    for key, entry in properties.items():
        path = reports_dir / f"{key}.json"
        if not path.is_file():
            results[key] = ["missing report"]
            continue
        try:
            report = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, UnicodeError, json.JSONDecodeError) as error:
            results[key] = [f"unreadable report: {error}"]
            continue
        if not isinstance(report, dict):
            results[key] = ["invalid report object"]
            continue

        problems = []
        reported_property = report.get("property")
        if not isinstance(reported_property, dict) or reported_property.get("id") != key:
            problems.append("wrong property ID")
        if report.get("tier") != tier:
            problems.append(f"wrong tier (expected {tier})")
        checks = report.get("checks")
        if not isinstance(checks, list) or not checks or any(
            not isinstance(row, dict) or type(row.get("ok")) is not bool
            or not isinstance(row.get("group"), str) or not isinstance(row.get("name"), str)
            for row in checks
        ):
            problems.append("missing or invalid checks")
        else:
            actual = [(row["group"], row["name"]) for row in checks]
            expected = verify.planned_checks(entry, tier)
            if actual != expected:
                missing = Counter(expected) - Counter(actual)
                extra = Counter(actual) - Counter(expected)
                if missing:
                    problems.append(f"missing required checks: {list(missing.elements())}")
                if extra:
                    problems.append(f"unexpected checks: {list(extra.elements())}")
                if not missing and not extra:
                    problems.append("wrong check order")
            if any(not row["ok"] for row in checks):
                problems.append("failed check")
        if report.get("passed") is not True:
            problems.append("failed or missing pass flag")
        if report.get("stable") is not True:
            problems.append("unstable run")
        if report.get("head") != head:
            problems.append("wrong revision")
        if report.get("dirty") is not False:
            problems.append("dirty run")
        if report.get("digest") != digest:
            problems.append("mismatched input digest")
        results[key] = problems
    return results


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reports-dir", type=Path, default=verify.REPORTS,
                        help="directory containing one <property ID>.json per integrated property")
    parser.add_argument("--tier", choices=("all", "fast", "medium", "extensive"), default="all")
    args = parser.parse_args(argv)
    try:
        properties = verify.registry()
        head = verify.version("git", "rev-parse", "HEAD")
        digest = verify.fingerprint()
        results = check_reports(properties, args.reports_dir, head, digest, args.tier)
    except (OSError, ValueError, KeyError) as error:
        parser.exit(2, f"Cannot check reports: {error}\n")
    for key, problems in results.items():
        print(f"{key}: {'; '.join(problems) if problems else 'PASS'}")
    passed = sum(not problems for problems in results.values())
    print(f"Baseline: {passed}/{len(results)} valid {args.tier} reports")
    return 0 if passed == len(results) else 1


if __name__ == "__main__":
    sys.exit(main())
