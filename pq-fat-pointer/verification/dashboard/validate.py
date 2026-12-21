"""Check static navigation and all declaration files against the exact Lean export."""
from __future__ import annotations

from collections import defaultdict
import hashlib
from html.parser import HTMLParser
import json
from pathlib import Path
from urllib.parse import unquote, urljoin, urlsplit

from inventory.index import digest
from manual.book import source_url
from register.__main__ import serialized
from register.capture import ROOT, sha
from register.core import Index
from register import examples

from . import brief, checksums, comparisons, engine, offline, separation, worksheets


class StaticLinks(HTMLParser):
    def __init__(self):
        super().__init__()
        self.ids = set()
        self.urls = []

    def handle_starttag(self, tag, attrs):
        attr = dict(attrs)
        anchor = attr.get("id")
        if anchor:
            if anchor in self.ids:
                raise ValueError("Duplicate section target " + anchor)
            self.ids.add(anchor)
        for key in ("href", "src"):
            if key in attr:
                self.urls.append((tag, attr[key]))


def check_links(out: Path, index: Index, report: dict) -> None:
    pages = {}
    for file in ("index.html", "manual/index.html"):
        page = StaticLinks()
        page.feed((out / file).read_text())
        page.close()
        pages["/verification/" + file] = page
    question_links, code_links, primary_sources = set(), set(), set()
    worksheet_links = set()
    for origin, page in pages.items():
        for tag, url in page.urls:
            address = urlsplit(urljoin(origin, url))
            if not url:
                raise ValueError("Empty target in " + origin)
            if address.scheme or address.netloc:
                if address.scheme != "https" or tag != "a":
                    raise ValueError(f"Unexpected external resource {url}")
                if origin.endswith("manual/index.html"):
                    primary_sources.add(url)
                continue
            if address.path == "/":
                continue  # The main benchmark page lives in the parent directory.
            path = unquote(address.path)
            if path.endswith("/"):
                path += "index.html"
            if not path.startswith("/verification/") or ".." in Path(path).parts:
                raise ValueError("Unexpected local URL " + url)
            if not (out / path.removeprefix("/verification/")).is_file():
                raise ValueError("Missing local file " + url)
            if origin.endswith("manual/index.html") and path.startswith("/verification/worksheets/"):
                worksheet_links.add(path)
            key = unquote(address.fragment)
            if not key or key in pages[path].ids:
                continue
            if path == "/verification/index.html":
                if key in {"questions", "declarations", "evidence", "examples", "decision", "overview", "rules"}:
                    continue
                if key.startswith("compare/") and key[8:] in {item[0] for item in comparisons.PAIRS}:
                    continue
                if key.startswith("question/") and key[9:] in report["packets"]:
                    if origin.endswith("manual/index.html"):
                        question_links.add(key[9:])
                    continue
                if key.startswith("lean/") and key[5:] in index:
                    if origin.endswith("manual/index.html"):
                        code_links.add(key[5:])
                    continue
            raise ValueError(f"Bad section target {url} on {origin}")
    digest = sha(out / "register.json")
    if worksheet_links != {f"/verification/worksheets/{digest}/{code}.txt" for code in report["packets"]}:
        raise ValueError("The manual does not link every worksheet")
    if question_links != report["packets"].keys():
        raise ValueError("The manual does not link every review question")
    for key, packet in report["packets"].items():
        first, *related = packet["roots"]
        if (source_url(report, index[first]) not in primary_sources
                or set(related) - code_links):
            raise ValueError("Missing Lean source or declaration links in " + key)


def check_terms(out: Path, index: Index, classification: dict) -> None:
    """Round-trip actual bytes, preserving arbitrary precision in Lean numerals."""
    data = json.loads((out / "names.json").read_text())
    coords = data["names"]
    owners = defaultdict(set)
    for key, row in index.items():
        for field in ("typeDeps", "valueDeps", "proofDeps"):
            for dep in row[field]:
                if dep != key:
                    owners[dep].add(key)
    names = {entry[0]: entry for entry in coords}
    if len(coords) != len(index) or names.keys() != index.keys():
        raise ValueError("Missing declaration or duplicate name")
    if len(data["edges"]) != len(coords):
        raise ValueError("Missing dependency rows")
    for position, groups in enumerate(data["edges"]):
        name = coords[position][0]
        if len(groups) != 3:
            raise ValueError("Expected three dependency groups")
        for field, refs in zip(("typeDeps", "valueDeps", "proofDeps"), groups, strict=True):
            if any(type(i) is not int or not 0 <= i < len(coords) for i in refs):
                raise ValueError("Invalid dependency position")
            actual = [coords[i][0] for i in refs]
            expected = sorted({n for n in index[name][field] if n in names and n != name})
            if actual != expected:
                raise ValueError(f"Incorrect {field} graph for {name}")
    seen = set()
    for chunk, key in enumerate(data["chunks"]):
        payload = (out / "terms" / (key + ".json")).read_bytes()
        if hashlib.sha256(payload).hexdigest() != key:
            raise ValueError("Term chunk hash mismatch")
        for offset, obj in enumerate(json.loads(payload)):
            name = obj["name"]
            if name in seen:
                raise ValueError("Repeated term " + name)
            seen.add(name)
            expected = [name, obj["module"], obj["kind"], classification[name], chunk,
                        offset, obj["line"], obj["private"]]
            if names[name] != expected or obj.pop("usedBy") != sorted(owners[name]):
                raise ValueError("Incorrect index or reverse link for " + name)
            obj["kernel"] = json.loads(obj.pop("kernelJson"))
            if obj != index[name] or obj["sha256"] != digest("statement", obj["kernel"]):
                raise ValueError("Exported declaration changed " + name)
    if seen != set(index):
        raise ValueError("Missing term payload")


def check_page(out: Path) -> None:
    """A cached payload from a different release must not be displayed."""
    html = (out / "index.html").read_text()
    has_graph = (out / "progress.json").exists() or "progress-sha256" in html or "graph.js" in html
    for name in (("register", "names", "progress") if has_graph else ("register", "names")):
        value = hashlib.sha256((out / (name + ".json")).read_bytes()).hexdigest()
        if html.count(f'<meta name="{name}-sha256" content="{value}">') != 1:
            raise ValueError("Inconsistent release page for " + name)


def validate(out: Path, report: dict, index: Index, mapping: dict, api: str) -> None:
    if ((out / "register.json").read_text() != serialized(report) or
            (out / "surface.tsv").read_text() != api):
        raise ValueError("Local and public registers differ")
    checksums.verify(out)
    records = (out / examples.FILE).read_bytes()
    examples.confirm(records, report["checked"]["examplesDigest"])
    if (out / comparisons.TRIALS).read_bytes() != comparisons.trial_table(report, records):
        raise ValueError("The caller and roster comparison table differs from the checked cases")
    engine.check()
    if (out / engine.FILE).read_bytes() != engine.TABLE.read_bytes():
        raise ValueError("Published dependency table differs from the engine graph")
    check_page(out)
    revision = worksheets.review_pin()
    if (out / "index.html").read_text().count(f'<meta name="review-revision" content="{revision}">') != 1:
        raise ValueError("Review material changed during the build")
    worksheets.check(out, report, index, revision)
    topics = json.loads((out / "names.json").read_text())
    from .progress import records as design_records
    if json.loads((out / "progress.json").read_bytes()) != design_records(report, topics):
        raise ValueError("Published dependencies differ from the decision records")
    if topics["decisions"] != brief.decisions(report):
        raise ValueError("Public design decisions differ from the review brief")
    if topics["pairs"] != comparisons.describe(report, records):
        raise ValueError("Paired examples differ from the checked cases")
    offline.check(out, report, topics["decisions"], revision, topics["pairs"])
    if topics["separation"] != separation.review(index):
        raise ValueError("Dependency boundary report differs from the checked definitions")
    for name, row in index.items():
        source = ROOT / report["modules"][row["module"]]["path"]
        if not source.is_file():
            raise ValueError("Missing Lean source for " + name)
    check_links(out, index, report)
    check_terms(out, index, mapping)
    for file in out.rglob("*"):
        if file.is_symlink() or (file.is_file() and file.suffix not in
                               {".js", ".css", ".html", ".svg", ".json", ".tsv", ".txt", ".zip"}):
            raise ValueError("Unexpected published file " + str(file))
        if file.is_file() and any(mark in file.read_bytes()
                                  for mark in (b"/home/di/", b"/tmp/blincs-", b"file:///")):
            raise ValueError("Local filesystem detail in " + str(file))
