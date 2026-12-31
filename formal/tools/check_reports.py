"""Check that every integrated property has a complete report for this checkout."""

import argparse
from collections import Counter
import json
from pathlib import Path
import re
import sys

import verify


def inspect_reports(properties, reports_dir, head, digest, tier="all", *, exact_revision=True, suite_digests=None):
    """Validate one snapshot per report and retain valid evidence's tested revision."""
    results, provenance = {}, {}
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
        tested_head = report.get("head")
        if exact_revision and tested_head != head:
            problems.append("wrong revision")
        elif not exact_revision and (not isinstance(tested_head, str)
                                     or not re.fullmatch(r"[0-9a-f]{40}", tested_head)):
            problems.append("invalid tested revision")
        if report.get("dirty") is not False:
            problems.append("dirty run")
        scoped = (suite_digests or {}).get(key) if not exact_revision else None
        if scoped is not None:
            if report.get("suite_digest") != scoped:
                problems.append("mismatched input digest")
        elif report.get("digest") != digest:
            problems.append("mismatched input digest")
        results[key] = problems
        if not problems:
            provenance[key] = dict(tested_head=tested_head, digest=report.get("digest"))
            if scoped is not None:
                provenance[key]["suite_digest"] = scoped
    return results, provenance


def check_reports(properties, reports_dir, head, digest, tier="all"):
    """Return strict per-property problems for the selected revision and inputs."""
    return inspect_reports(properties, reports_dir, head, digest, tier)[0]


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
