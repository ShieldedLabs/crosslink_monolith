"""Export the local TOML catalogue with source references pinned to Git HEAD."""

import argparse
from functools import cache
from graphlib import TopologicalSorter
import json
from pathlib import Path
import subprocess
import tomllib
from urllib.parse import quote
import webbrowser

import verify
import human_review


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
            hits = verify.references(text, symbol)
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
            label = "Equivocation" if rule["id"] == "Votes" else "Rule " + rule["id"].removeprefix("TL")
            link = self.link(path, label)
            if link["url"]:
                line = verify.draft_line(rule["id"], self.read(path)[0])
                link["url"] += f"#L{line}"
            rule["source"] = link
        for group in entry["correspondence"].values():
            files = [group[k] for k in ("spec", "model") if k in group] + group["configs"]
            group["links"] = [self.link(folder / file) for file in files]
            for claim in group["claims"]:
                if name := claim.get("invariant") or claim.get("temporal"):
                    claim["operator"] = self.operator(folder / files[0], name)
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


def attach_explainers(entries, sources, explainers):
    """Join explanatory text by canonical ID, including nested obligations."""
    rows = {row["id"]: (row, item) for item in entries.values()
            for row in [item, *item.get("obligations", [])]}
    for key, guide in explainers.items():
        if key not in rows:
            raise ValueError(f"Unknown explainer ID {key}")
        if not isinstance(guide, dict) or not guide.get("explanation") or (
            guide.keys() - {"explanation", "example", "python", "predicate", "next"}
            or not all(isinstance(v, str) and v.strip() for v in guide.values())
        ):
            raise ValueError(f"Invalid explainer for {key}")
        row, parent = rows[key]
        row["explainer"] = info = guide.copy()
        if ref := info.pop("predicate", None):
            label, _, name = ref.partition("#")
            path = parent.get("artifacts", {}).get(label)
            if not path or not name:
                raise ValueError(f"Invalid predicate for {key}: {ref}")
            if review := parent.get("human_review"):
                if path != review["spec"] or name not in review["statements"] or (
                        row is not parent and row.get("predicate") != name):
                    raise ValueError(f"Explainer {key} does not match its reviewed predicate")
            info["operator"] = sources.operator(path, name)
        if target := info.get("next"):
            if target not in explainers or target == key:
                raise ValueError(f"Invalid next explainer for {key}: {target}")
            info["next"] = dict(id=target, title=rows[target][0]["title"])


def review_links(entries):
    """Keep design dependencies separate from the executable ZIP rerun graph."""
    rows = {r["id"]: r for p in entries.values() for r in [p, *p.get("obligations", [])]}
    graph = TopologicalSorter()
    for key, row in rows.items():
        refs = []
        for field in ("prerequisites", "review_with"):
            targets = row.get(field, [])
            if not isinstance(targets, list) or not all(isinstance(t, str) for t in targets):
                raise ValueError(f"{key} invalid {field}")
            refs.extend(targets)
        if key in refs or len(set(refs)) != len(refs) or not set(refs) <= rows.keys():
            raise ValueError(f"{key} invalid review links: {refs}")
        graph.add(key, *row.get("prerequisites", []))
    graph.prepare()  # Reject cycles in prerequisites. Related checks may refer to each other.
    for key, row in rows.items():
        for target in row.get("prerequisites", []):
            rows[target].setdefault("required_by", []).append(key)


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
        # A commit of the exact checked files does not invalidate the run.
        # The fingerprint covers all consensus sources used by these suites.
        data["matches"] = data["stable"] and data["digest"] == digest
        item["report"] = {key: data[key] for key in
                          ("started", "head", "dirty", "tier", "passed", "matches", "checks")}
    db = tomllib.loads((verify.ROOT / "formal/properties.toml").read_text(encoding="utf-8"))
    for item in db.get("candidate", []):
        if item["id"] in entries:
            raise ValueError(f"Duplicate ID {item['id']}")
        paths = dict.fromkeys(row["source"] for row in [item, *item.get("obligations", [])]
                              if "source" in row)
        item["links"] = [sources.link(path) for path in paths]
        item["links"].extend(sources.link(path, label)
                             for label, path in item.get("artifacts", {}).items())
        entries[item["id"]] = item
    ids = set(entries)
    for item in entries.values():
        for obligation in item.get("obligations", []):
            if not all(obligation.get(k) for k in ("id", "title", "category", "requirement")):
                raise ValueError(f"Incomplete obligation under {item['id']}")
        for key in [*item.get("aliases", []), *(o["id"] for o in item.get("obligations", []))]:
            if key in ids:
                raise ValueError(f"Duplicate ID {key}")
            ids.add(key)
        if not all(item.get(k) for k in ("id", "category", "title", "origin", "requirement")):
            raise ValueError(f"Incomplete entry {item.get('id')}")
    review_links(entries)
    guides = tomllib.loads((verify.ROOT / "formal/explainers.toml").read_text(encoding="utf-8"))
    attach_explainers(entries, sources, guides)
    return dict(head=head, entries=list(entries.values()), order=order,
                human_reviews=human_review.review_summary(root=verify.ROOT),
                human_review_history=human_review.load_reviews(root=verify.ROOT))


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
