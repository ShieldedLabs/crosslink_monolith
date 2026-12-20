"""Generate the flat review manual from the exact same checked register as the browser."""
from __future__ import annotations

import html
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
from urllib.parse import quote, unquote

from register.capture import git, read, V

ROOT = V / "manual"
REPO = "https://github.com/ShieldedLabs/crosslink_monolith"
STATUS = {"proved": "Proved in Lean", "open": "Open goal", "conditional": "Conditional theorem",
          "definition": "Proposed definition"}
EVIDENCE = {"pilot": "Extracted Rust pilot", "none": "No implementation evidence",
            "kernel": "Mathematical model", "fixtures": "Fixture comparisons"}


def source_url(report: dict, row: dict) -> str:
    path = report["modules"][row["module"]]["path"]
    line = f'#L{row["line"]}' if row["line"] else ""
    return f"{REPO}/blob/{report['source']}/pq-fat-pointer/{quote(path)}{line}"


def literal(value: str) -> str:
    if "`" in value or "\n" in value:
        raise ValueError("Unexpected literal in review metadata")
    return f"`{value}`"


def expression(row: dict, index: dict) -> str:
    """A readable presentation. Canonical terms remain available separately."""
    lines = [row["name"], row["type"]]
    if row["kind"] == "def" and row.get("value"):
        lines += ["", row["value"]]
    if row["kind"] == "inductive":
        for dep in row["valueDeps"]:
            field = index.get(dep)
            if field and field["kind"] == "ctor":
                lines += ["", dep, field["type"]]
    if any("```" in line for line in lines):
        raise ValueError("Unexpected fence inside a declaration")
    return "```\n" + "\n".join(lines).strip() + "\n```"


def document(report: dict, index: dict, revision: str, digest: str) -> str:
    packets = report["packets"]
    checked = report["checked"]
    source = report["source"]
    base = read(V / "baseline.toml")
    summary = report["summary"]
    out = ['import VersoManual\nopen Verso.Genre Manual',
           '#doc (Manual) "BLINCS-128 flat certificates" =>',
           '%%%\nshortTitle := "Flat certificates"\n%%%',
           "Flat only. Recursion excluded. This is the proposed application and security "
           "contract at the M2 design checkpoint.",
           "Start with the [design decisions](../index.html#decision) to see the primary and supporting "
           "questions in reading order or download all worksheets together. "
           f"Open obligations come first in the [review register](../index.html#questions). "
           f"Inspect the [Lean declarations](../index.html#declarations) or the "
           f"[checked code at {source[:10]}]({REPO}/tree/{source}/pq-fat-pointer).",
           (ROOT / "chapters.md").read_text().strip().replace(
               "https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#",
               "../index.html#"),
           "# Replay and evidence",
           f"Checked source revision `{source}`. The production baseline remains at "
           f"[{base['revision'][:10]}]({REPO}/tree/{base['revision']}/pq-fat-pointer). "
           "The numbers on the benchmark page concern production measurements. "
           "They do not measure verification in Lean. Read the "
           f"[engine guide]({REPO}/blob/{revision or 'formal/blincs-flat'}/pq-fat-pointer/verification/ENGINE.md) "
           "and the [resolved build dependencies](../engine-dependencies.tsv) "
           "to distinguish the production entry points from the roster pilot. "
           f"The [separate compatibility checks]({REPO}/tree/{revision or 'formal/blincs-flat'}/pq-fat-pointer/verification/observations) "
           "record how the preserved engine reproduced two complete flat proofs. "
           "The timings from those checks are excluded from the benchmark series.",
           f"The pinned official Lean kernel ({checked['kernel'][0]}) checked the combined import "
           f"closure using `leanchecker --fresh`. The full inventory includes "
           f"{summary['distinct']:,} distinct declarations in {summary['modules']} local modules, "
           "including legacy modules, generated declarations and internal helpers. "
           "The register separates reuse candidates from historical work.",
           f"Regeneration uses [Charon](https://github.com/AeneasVerif/charon/tree/"
           f"{checked['extraction']['profile']['pins']['charon']}) and "
           f"[Aeneas](https://github.com/AeneasVerif/aeneas/tree/"
           f"{checked['extraction']['profile']['pins']['aeneas']}) for "
           f"`{checked['extraction']['profile']['target']['triple']}`. "
           f"The complete [profile]({REPO}/blob/{source}/pq-fat-pointer/verification/rust/extraction.toml) "
           "records the compilation options, features and dependency restrictions.",
           f"The public screen returned {checked['screen'][1]} eligible and {checked['screen'][2]} "
           f"ineligible results across {checked['screen'][0]} inputs. "
           f"The Aeneas interpreter returned {checked['direct'][1]} positive offsets and "
           f"{checked['direct'][2]} normal rejections in {checked['direct'][0]} direct executions. "
           f"Both readers reconstructed all three regions for {checked['regions'][0]} successes, "
           f"including {checked['regions'][1]} checked directly with the generated translation. "
           f"The checks compared {checked['admission'][0]} admission decisions, "
           f"{checked['raw'][0]} raw witness decisions including two full 1,024-signature fixtures, "
           f"and {checked['traced']} decoded small cases against the ordered plan. "
           f"Included in the raw decisions were {checked['layouts']} malformed layouts rejected by both and "
           f"{checked['sparse'][0]} sparse votes with {checked['sparse'][1]} acceptances and "
           f"{checked['sparse'][2]} rejections. "
           f"The compiled Lean signer independently reproduced all {checked['signing']['bytes']:,} "
           "bytes of the public test signature and verified it. "
           f"The WOTS-MT placement equations accepted all {checked['placements'][0]} positive "
           f"comparison rows and rejected {checked['placements'][1]} variants. "
           f"A separate pair of signatures matched all {checked['orderedCalls']:,} ordered BLAKE3 requests "
           f"and responses. The separate wire checks included {checked['corrupted']} corrupted rows "
           f"and {checked['wires']:,} matrix columns.",
           f"The [two-file comparison](../index.html#compare/full) used {len(checked['rosters'])} sets of inputs. "
           f"The Rust pilot admitted {sum(r['admitted'] for r in checked['rosters'])} buffers. "
           f"Lean found {sum(r['matched'] for r in checked['rosters'])} that also matched the caller’s "
           "requirements and a valid opened vote on exactly the same members. "
           "This comparison leaves the hint contents and proof body unchecked. "
           "The [combined trials](../rosters.tsv) list both outcomes and the file digests.",
           "The [evidence page](../index.html#evidence) lists the pinned inputs, sample results "
           "and boundaries of the combined check. [Browse individual cases](../index.html#examples) "
           "or download the [case records](../examples.tsv) for the expected and observed results, "
           "input lengths, proof region sizes, file digests and disclosed trace comparisons. "
           "Download the [register](../register.json) "
           "to inspect both fingerprints for each question.",
           (f"Review material and reproduction instructions at [`{revision[:10]}`]"
            f"({REPO}/tree/{revision}/pq-fat-pointer/verification). "
            f"The register SHA-256 digest is `{digest}`." if revision else
            "Local preview. The review material has no clean revision."),
           "## Assumptions and external responsibilities"]
    for key, assumption in sorted(report["trust"].items()):
        out.append(f"{literal(key)} — {assumption}")
    for start, title in [(True, "Open review questions"), (False, "Definitions and proved results")]:
        out.append(f"# {title}")
        for code, p in sorted(packets.items()):
            if (p["formal"] == "open") != start:
                continue
            row = index[p["roots"][0]]
            out += [f"## {code} · {p['title']}",
                    f"{STATUS[p['formal']]} · {EVIDENCE[p['implementation']]} · "
                    f"Human review {p['human']}" +
                    (" · Build evidence changed since review" if p["reviewedBuild"] == "changed" else ""),
                    p["question"], p["meaning"], p["limit"],
                    "The review depends on " + ", ".join(literal(k) for k in ["foundation", *p["trust"]]) + ".",
                    f"[View this question](../index.html#question/{code}) "
                    f"or [read the primary Lean source]({source_url(report, row)}). "
                    f"[Download the worksheet](../worksheets/{digest}/{code}.txt).",
                    expression(row, index)]
            if len(p["roots"]) > 1:
                links = [f"[{literal(n)}](../index.html#lean/{quote(n, safe='')})"
                         for n in p["roots"][1:]]
                out.append("Related declarations include " + ", ".join(links) + ".")
    return "\n\n".join(out) + "\n"


def normalize(page: str, source: str) -> str:
    """Fix links in pinned Verso's static, single-page, search-free variant."""
    # This version emits references to the disabled search assets in the head.
    # Browser search and the declaration explorer are sufficient here.
    page = re.sub(r'(?m)^[ \t]*<(?:link|script) [^\n]*(?:-verso-search/|cdn\.jsdelivr\.net/npm/marked@)[^\n]*\n',
                  "", page)
    targets = {number: anchor for anchor, number in
               re.findall(r'<h[2-6] id="([^"]+)">\s*([\d.]+)\.\s', page)}
    if not targets:
        raise ValueError("Missing numbered manual headings")

    def local(m):
        number = m[1]
        return f'<a href="#{targets[number]}"><span class="number">{number}.</span>'

    page = re.sub(r'<a href=""><span class="number">([\d.]+)\.</span>', local, page)
    # Links to sections also work offline, without a redirection service.
    page = re.sub(r'href="find/\?domain=Verso\.Genre\.Manual\.section&amp;name=([^"]+)"',
                  lambda m: 'href="#' + html.escape(unquote(m[1]), quote=True) + '"', page)
    page = page.replace(' title="Permalink">🔗', ' title="Permalink" aria-label="Permalink">#')
    page = page.replace('<html>', '<html lang="en">', 1)
    page = re.sub(r'<meta name="viewport"[^>]*>',
                  '<meta name="viewport" content="width=device-width, initial-scale=1">', page)
    page = page.replace('href=""', 'href="#book-top"').replace("<body>", '<body id="book-top">', 1)
    page = page.replace('<ul id="meta-links">',
                        '<ul id="meta-links"><li><a href="../index.html">Review register</a></li>')
    page = page.replace("tree/formal/blincs-flat/pq-fat-pointer/verification",
                        f"tree/{source}/pq-fat-pointer/verification")
    # Pinned Verso renders both the side panel and the chapter list with
    # unlabeled checkboxes. Keep both usable with scripts disabled.
    for field, label in [('id="toggle-toc"', "Navigation"), ('class="toggle-split-toc"', "Show chapters")]:
        prefix = '<input type="checkbox" ' + field
        if page.count(prefix) != 1:
            raise ValueError("Check the manual navigation controls")
        page = page.replace(prefix, prefix + f' aria-label="{label}"', 1)
    page = page.replace("</head>", '<link rel="stylesheet" href="reader.css">'
                        '<script defer="defer" src="reader.js"></script></head>', 1)
    if any(mark in page for mark in ('href=""', '-verso-search/', 'cdn.jsdelivr.net/',
                                     'src="http', 'href="find/')):
        raise ValueError("Unexpected external script or unresolved manual link")
    anchors = set(re.findall(r' id="([^"]+)"', page))
    missing = {unquote(k) for k in re.findall(r'href="#([^"]+)"', page)} - anchors
    if missing:
        raise ValueError(f"Unresolved manual sections {sorted(missing)[:3]}")
    return page


def produce(report: dict, index: dict, out: Path, revision: str, digest: str) -> None:
    if (ROOT / "lean-toolchain").read_text().strip() != report["checked"]["pins"]["lean"]:
        raise ValueError("The manual requires the same Lean toolchain")
    (ROOT / "Manual.lean").write_text(document(report, index, revision, digest))
    with tempfile.TemporaryDirectory(prefix="blincs-manual-") as scratch:
        subprocess.run(["lake", "exe", "flatManual", "--output", scratch, "--with-html-single",
                        "--without-html-multi", "--without-tex"], cwd=ROOT, check=True)
        for dep in json.loads((ROOT / "lake-manifest.json").read_text())["packages"]:
            path = ROOT / ".lake/packages" / dep["name"]
            if git(path, "rev-parse", "HEAD") != dep["rev"] or git(path, "status", "--porcelain"):
                raise ValueError("Unpinned manual dependency " + dep["name"])
        folder = Path(scratch) / "html-single"
        page = normalize((folder / "index.html").read_text(), report["source"])
        out.mkdir()
        for filename in ["book.css", "verso-vars.css", "toc-resize.js"]:
            shutil.copyfile(folder / filename, out / filename)
        for filename in ["reader.css", "reader.js"]:
            shutil.copyfile(ROOT / filename, out / filename)
        (out / "index.html").write_text(page)
        shutil.copyfile(ROOT / ".lake/packages/verso/LICENSE", out / "verso-license.txt")
