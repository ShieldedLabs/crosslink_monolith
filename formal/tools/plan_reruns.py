"""Plan or run serial property checks against a selected clean source revision.

The pilot scopes two properties to their tracked inputs. Other suites retain
the shared fingerprint. ZIP rule dependencies add downstream suites when their
evidence needs refreshing. Matching checked inputs permit reuse across commits.
"""

import argparse
from collections import Counter
import json
from pathlib import Path
import re
import shlex
import subprocess
import sys

import check_reports
import verify


RUNNABLE = {"NET-S001", *verify.FORK_RULES, *verify.TENDERLINK}


def safe_reports_dir(path):
    """Only read regular per-property reports under the checkout's reports tree."""
    if ".." in path.parts:
        raise ValueError("unsafe reports directory")
    path = path if path.is_absolute() else verify.ROOT / path
    base = verify.REPORTS.resolve(strict=True)
    root = verify.ROOT.resolve(strict=True)
    if not base.is_relative_to(root) or not path.is_relative_to(verify.REPORTS):
        raise ValueError("reports directory must be under formal/reports in this checkout")
    current = verify.REPORTS
    if current.is_symlink() or not current.is_dir():
        raise ValueError("unsafe reports directory")
    for part in path.relative_to(verify.REPORTS).parts:
        if part in ("..", "."):
            raise ValueError("unsafe reports directory")
        current = current / part
        if current.is_symlink() or not current.is_dir():
            raise ValueError("unsafe reports directory")
    return current


def safe_report_files(properties, reports_dir):
    for key in properties:
        path = reports_dir / f"{key}.json"
        if path.is_symlink() or (path.exists() and not path.is_file()):
            raise ValueError(f"unsafe report file for {key}")


def dependency_graph(properties):
    """Return only executable rule prerequisites (never review_with/prerequisites)."""
    ordered = verify.rule_order(properties)
    owners = {entry["rule"]["id"]: entry["id"] for entry in ordered}
    graph = {key: set() for key in properties}
    for entry in properties.values():
        refs = entry["rule"]["depends_on"] if "rule" in entry else entry.get("depends_on", [])
        for ref in refs:
            if ref not in owners:
                raise ValueError(f"unknown executable rule dependency: {ref}")
            graph[owners[ref]].add(entry["id"])
    return graph


def plan(properties, reports_dir, head, digest, tier="all", *, exact_revision=False, suite_digests=None):
    """Return direct report problems, transitive downstream causes and ordered commands."""
    if set(properties) - RUNNABLE:
        raise ValueError(f"unrunnable registered properties: {sorted(set(properties) - RUNNABLE)}")
    safe_report_files(properties, reports_dir)
    problems, provenance = check_reports.inspect_reports(
        properties, reports_dir, head, digest, tier, exact_revision=exact_revision,
        suite_digests=suite_digests)
    graph = dependency_graph(properties)
    scoped_valid = {key for key, origin in provenance.items() if "suite_digest" in origin}
    # Registry/review order keeps prerequisite suites ahead of their dependents.
    order = [entry["id"] for entry in verify.rule_order(properties)]
    order += [key for key in properties if key not in order]
    reasons = {key: [] for key in properties}
    for key in order:
        if not problems[key]:
            continue
        todo = [key]
        visited = set()
        while todo:
            parent = todo.pop()
            for dependent in sorted(graph[parent]):
                # A coarse upstream freshness gap does not invalidate a clean
                # scoped report that covered the full shared input tree itself.
                if (dependent in scoped_valid and
                        problems[key] in (["missing report"], ["mismatched input digest"])):
                    continue
                if dependent not in visited:
                    visited.add(dependent)
                    reasons[dependent].append(key)
                    todo.append(dependent)
    selected = [key for key in order if problems[key] or reasons[key]]
    commands = {key: ["python3", "-B", "formal/tools/verify.py", "--property", key,
                      "--tier", tier, "--strict"] for key in selected}
    # Assign one summary status per property while retaining all failure reasons.
    categories = {}
    for key in order:
        issues = problems[key]
        if not issues:
            category = "valid"
        elif issues == ["missing report"]:
            category = "missing"
        elif any(issue.startswith("failed") for issue in issues):
            category = "failed"
        elif any(issue in ("unstable run", "wrong revision", "dirty run",
                           "mismatched input digest") for issue in issues):
            category = "stale"
        else:
            category = "invalid"
        categories[key] = category
    counts = Counter(categories.values())
    summary = {name: counts[name] for name in ("valid", "missing", "failed", "stale", "invalid")}
    reused = {key: origin for key, origin in provenance.items() if origin["tested_head"] != head}
    return dict(source_head=head, source_digest=digest, tier=tier, total=len(properties),
                evidence_policy="exact-revision" if exact_revision else "checked-inputs",
                report_provenance=provenance, reused_reports=reused,
                summary=summary, categories=categories,
                problems={key: problems[key] for key in order if problems[key]},
                downstream_of={key: sorted(set(reasons[key])) for key in selected if reasons[key]},
                selected=selected, commands=commands)


def source_identity():
    if verify.version("git", "status", "--porcelain", "--untracked-files=all"):
        raise ValueError("checkout has uncommitted changes; commit or remove them before planning")
    return verify.version("git", "rev-parse", "HEAD"), verify.fingerprint()


def run_batch(result, selected, identity):
    failed = []
    for key in selected:
        if source_identity() != identity:
            raise ValueError("checkout changed during verification")
        command = [sys.executable, *result["commands"][key][1:]]
        print(f"Running {key}", flush=True)
        if subprocess.run(command, cwd=verify.ROOT).returncode:
            failed.append(key)
    if source_identity() != identity:
        raise ValueError("checkout changed during verification")
    print(f"Completed {len(selected) - len(failed)}/{len(selected)} selected suites.")
    if failed:
        print("Failed suites: " + ", ".join(failed), file=sys.stderr)
    return int(bool(failed))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--show-source", action="store_true",
                        help="print clean checkout HEAD and input digest without inspecting reports")
    parser.add_argument("--source-head", help="full 40-character checkout commit ID")
    parser.add_argument("--source-digest", help="64-character checkout input fingerprint")
    parser.add_argument("--reports-dir", type=Path, default=verify.REPORTS)
    parser.add_argument("--tier", choices=("all", "fast", "medium", "extensive"), default="all")
    parser.add_argument("--exact-revision", action="store_true",
                        help="require reports tested at this exact commit, as for an attestation")
    parser.add_argument("--json", action="store_true", help="emit a machine-readable plan")
    parser.add_argument("--summary-only", action="store_true",
                        help="show counts and source identity without individual rerun commands")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--run", action="store_true", help="execute the selected reruns")
    mode.add_argument("--full", action="store_true", help="execute every suite in scope")
    parser.add_argument("--property", choices=sorted(RUNNABLE), action="append",
                        help="limit the execution batch to these properties")
    args = parser.parse_args(argv)
    try:
        head, digest = source_identity()
        executing = args.run or args.full
        if executing and (args.json or args.summary_only or args.show_source
                          or args.reports_dir != verify.REPORTS):
            raise ValueError("batch execution uses the default reports directory and console output")
        if args.property and not executing:
            raise ValueError("--property requires --run or --full")
        if args.summary_only and args.json:
            raise ValueError("--summary-only cannot be combined with --json")
        if args.show_source:
            if args.source_head or args.source_digest:
                raise ValueError("--show-source cannot be combined with --source-head/--source-digest")
            print(f"source_head={head}\nsource_digest={digest}")
            return 0
        if executing and args.source_head is None and args.source_digest is None:
            args.source_head, args.source_digest = head, digest
        if not args.source_head or not args.source_digest:
            raise ValueError("supply both --source-head and --source-digest (see --show-source)")
        if not re.fullmatch(r"[0-9a-f]{40}", args.source_head) or not re.fullmatch(
                r"[0-9a-f]{64}", args.source_digest):
            raise ValueError("source identity must be a full lowercase SHA-1 HEAD and SHA-256 digest")
        if (head, digest) != (args.source_head, args.source_digest):
            raise ValueError("requested source identity differs from the clean checkout")
        properties = verify.registry()
        directory = safe_reports_dir(args.reports_dir)
        result = plan(properties, directory, head, digest, args.tier,
                      exact_revision=args.exact_revision,
                      suite_digests=(verify.suite_fingerprints(head)
                                     if not args.exact_revision and
                                     verify.SUITE_MODEL_EXCLUSIONS.keys() & properties.keys()
                                     else None))
        if source_identity() != (head, digest):
            raise ValueError("checkout changed while planning; retry with a fresh source identity")
        if executing:
            keys = list(result["categories"]) if args.full else result["selected"]
            selected = [key for key in keys if not args.property or key in args.property]
            for key in selected:
                result["commands"].setdefault(key, ["python3", "-B", "formal/tools/verify.py",
                                                    "--property", key, "--tier", args.tier, "--strict"])
            return run_batch(result, selected, (head, digest))
    except (OSError, ValueError, KeyError) as error:
        parser.exit(2, f"Cannot plan reruns: {error}\n")
    if args.json:
        print(json.dumps(result, indent=2))
    else:
        print(f"Source HEAD: {head}\nSource digest: {digest}\nTier: {args.tier}")
        print(f"Evidence policy: {result['evidence_policy']}")
        reused = Counter(origin["tested_head"] for origin in result["reused_reports"].values())
        for tested_head, count in sorted(reused.items()):
            print(f"Reused: {count} report(s) tested at {tested_head}; checked inputs match")
        print(f"Baseline: {result['summary']['valid']}/{result['total']} valid; "
              + ", ".join(f"{name} {result['summary'][name]}" for name in
                          ("missing", "failed", "stale", "invalid")))
        print(f"Selected: {len(result['selected'])}/{len(properties)} suites; no suites run")
        for key in [] if args.summary_only else result["selected"]:
            issues = result["problems"].get(key, [])
            causes = result["downstream_of"].get(key, [])
            print(f"{key}: {'; '.join(issues) if issues else 'downstream dependency'}"
                  + (f" (downstream of {', '.join(causes)})" if causes else ""))
            print("  " + shlex.join(result["commands"][key]))
    return 0


if __name__ == "__main__":
    sys.exit(main())
