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


def definition(source, name):
    """Extract one top-level operator from the registry's TLA+ modules."""
    start = verify.declarations(source)[name]
    lines = source.splitlines()
    end = start
    for line in lines[start:]:
        if line and not line[0].isspace():
            break
        end += 1
    code = "\n".join(lines[start-1:end]).rstrip()
    return start, start + code.count("\n"), code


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
        start, end, link["code"] = definition(self.read(str(path))[0], name)
        if link["url"]:
            link["url"] += f"#L{start}-L{end}"
        return link

    def integrated(self, entry):
        folder = Path(entry["directory"])
        review = entry["human_review"]
        entry["operators"] = [self.operator(folder / review["spec"], name)
                              for name in review["statements"] + review["definitions"]]
        artifacts = entry["artifacts"]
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


def catalogue(report=None):
    head = verify.version("git", "rev-parse", "HEAD")
    sources = Sources(head)
    entries = verify.registry()
    for item in entries.values():
        sources.integrated(item)
    reports = [report] if isinstance(report, Path) else report or []
    digest = verify.fingerprint() if reports else None
    for path in reports:
        data = json.loads(path.read_text(encoding="utf-8"))
        item = entries[data["property"]["id"]]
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
    return dict(head=head, entries=list(entries.values()))


def render(data):
    template = Path(__file__).with_name("browser.html").read_text(encoding="utf-8")
    return template.replace("/*CATALOGUE*/", json.dumps(data).replace("<", r"\u003c"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", action="append", nargs="?", type=Path, const=verify.REPORTS / "results.json",
                        help="include the latest local verification report or a named JSON file (repeatable)")
    parser.add_argument("--open", action="store_true", help="open in the default browser")
    args = parser.parse_args()
    output = verify.REPORTS / "index.html"
    try:
        output.write_text(render(catalogue(args.report)), encoding="utf-8")
    except (ValueError, KeyError, OSError) as error:
        parser.error(str(error))
    print(output)
    if args.open:
        webbrowser.open(output.as_uri())
