"""Export the local TOML catalogue with source references pinned to Git HEAD."""

import argparse
from functools import cache
import json
from pathlib import Path
import re
import subprocess
import tomllib
from urllib.parse import quote
import webbrowser

import verify


class Sources:
    def __init__(self, head):
        self.base = f"https://github.com/ShieldedLabs/crosslink_monolith/blob/{head}/"
        self.head = head

    @cache
    def read(self, path):
        target = (verify.ROOT / path).resolve()
        if not target.is_relative_to(verify.ROOT):
            raise ValueError(f"Source outside repository: {path}")
        source = target.read_text(encoding="utf-8")
        committed = subprocess.run(
            ["git", "show", f"{self.head}:{path}"], cwd=verify.ROOT, encoding="utf-8",
            capture_output=True, check=False,
        )
        return source, committed.returncode == 0 and committed.stdout == source

    def link(self, path, label=None, symbol=None):
        path = str(path)
        text, pinned = self.read(path)
        url = self.base + quote(path)
        if symbol:
            hits = list(re.finditer(r"\b(?:fn|def)\s+" + re.escape(symbol) + r"\b",
                                    text))
            if len(hits) != 1:
                raise ValueError(f"Expected one definition of {path}#{symbol}")
            url += f"#L{text.count(chr(10), 0, hits[0].start()) + 1}"
        return dict(title=label or Path(path).name, url=url if pinned else None)

    def operator(self, path, name):
        link = self.link(path, name)
        start, end, link["code"] = verify.definition(self.read(str(path))[0], name)
        if link["url"]:
            link["url"] += f"#L{start}-L{end}"
        return link

    def integrated(self, entry):
        folder = Path(entry["directory"])
        review = entry["human_review"]
        entry["operators"] = [self.operator(review["spec"], name)
                              for name in review["statements"] + review["definitions"]]
        artifacts = entry["artifacts"]
        if rule := entry.get("rule"):
            path = artifacts["Draft ZIP"]
            link = self.link(path, "Rule " + rule["id"])
            if link["url"]:
                lines = self.read(path)[0].splitlines()
                line = next(i for i, text in enumerate(lines, 1) if text.startswith(link["title"] + "."))
                link["url"] += f"#L{line}"
            rule["source"] = link
        for group in entry["correspondence"].values():
            files = [group[k] for k in ("spec", "model") if k in group] + group["configs"]
            group["links"] = [self.link(folder / file) for file in files]
            for claim in group["claims"]:
                if "invariant" in claim:
                    claim["operator"] = self.operator(folder / files[0], claim["invariant"])
                claim["links"] = []
                for ref in claim.get("inspect", []):
                    label, _, symbol = ref.partition("#")
                    claim["links"].append(self.link(artifacts[label], ref, symbol))
        entry["links"] = [dict(self.link(path, label), path=path)
                          for label, path in artifacts.items()]


def attach_impact(entries):
    """Compute transitive dependents in review order, including the edited rule itself."""
    # A check derived from multiple rules (e.g. FC-S006) has no ZIP rule of its own.
    ordered = verify.rule_order(entries) + [p for p in entries.values() if "depends_on" in p]
    nodes = {}
    for item in ordered:
        rule = item.get("rule", item)
        name = rule["id"]
        nodes[name] = item["impact"] = dict(id=name, depends_on=rule["depends_on"],
                                            used_by=[], rerun=[])
    for name, node in nodes.items():
        affected = {name}
        for key, other in nodes.items():
            deps = other["depends_on"]
            if name in deps:
                node["used_by"].append(key)
            if key in affected or affected.intersection(deps):
                affected.add(key)
                node["rerun"].append(key)
    return list(nodes)


def catalogue(report=None, all_reports=False):
    head = verify.version("git", "rev-parse", "HEAD")
    sources = Sources(head)
    entries = verify.registry()
    order = attach_impact(entries)
    for item in entries.values():
        sources.integrated(item)
    reports = [report] if isinstance(report, Path) else report or []
    if all_reports:
        reports = [verify.REPORTS / f"{key}.json" for key in entries
                   if (verify.REPORTS / f"{key}.json").is_file()]
    digest = verify.fingerprint() if reports else None
    for path in reports:
        data = json.loads(path.read_text(encoding="utf-8"))
        item = entries[data["property"]["id"]]
        if all_reports and path.stem != item["id"]:
            raise ValueError(f"Unexpected property in {path}")
        data["matches"] = (data["head"] == head and data["stable"]
                           and data["digest"] == digest)
        item["report"] = {key: data[key] for key in
                          ("started", "head", "dirty", "tier", "passed", "matches", "checks")}
    db = tomllib.loads((verify.ROOT / "formal/properties.toml").read_text(encoding="utf-8"))
    for item in db.get("candidate", []):
        if item["id"] in entries:
            raise ValueError(f"Duplicate ID {item['id']}")
        item["links"] = [sources.link(item["source"])] if "source" in item else []
        entries[item["id"]] = item
    for item in entries.values():
        if not all(item.get(k) for k in ("id", "category", "title", "origin", "requirement")):
            raise ValueError(f"Incomplete entry {item.get('id')}")
    return dict(head=head, entries=list(entries.values()), order=order)


def render(data):
    template = Path(__file__).with_name("browser.html").read_text(encoding="utf-8")
    return template.replace("/*CATALOGUE*/", json.dumps(data).replace("<", r"\u003c"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    reports = parser.add_mutually_exclusive_group()
    reports.add_argument("--all-reports", action="store_true",
                         help="include each integrated property's latest local report, if present")
    reports.add_argument("--report", action="append", nargs="?", type=Path, const=verify.REPORTS / "results.json",
                        help="include the latest local verification report or a named JSON file (repeatable)")
    parser.add_argument("--open", action="store_true", help="open in the default browser")
    args = parser.parse_args()
    output = verify.REPORTS / "index.html"
    try:
        output.write_text(render(catalogue(args.report, args.all_reports)), encoding="utf-8")
    except (ValueError, KeyError, OSError) as error:
        parser.error(str(error))
    print(output)
    if args.open:
        webbrowser.open(output.as_uri())
