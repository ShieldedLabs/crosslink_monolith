"""Render a portable, local dashboard from the latest verification results."""

from html import escape
import json
import os
from pathlib import Path
from urllib.parse import quote


ROOT = Path(__file__).resolve().parents[2]
DEST = ROOT / "formal/reports"


def link(path, text):
    href = quote(os.path.relpath(ROOT / path, DEST))
    return f'<a href="{href}">{escape(text)}</a>'


def details(items):
    return "".join(f"<li>{escape(line)}</li>" for line in items)


def render(data, current):
    prop = data["property"]
    rows = data["checks"]
    out = Path(data["output"])
    status = "Checks passed" if data["passed"] else "Checks failed"
    color = "#126346" if data["passed"] else "#ad362f"
    directory = Path(current["directory"])
    review = "".join(
        f"<li>{link(directory / path, path)}<br>{escape(question)}</li>"
        for path, question in current["human_review"].items()
    )
    artifacts = {"Property directory": current["directory"], **current["artifacts"]}
    sources = "".join(link(path, title) for title, path in artifacts.items())
    bars = ""
    slowest = max(0.001, *(r["seconds"] for r in rows))
    for group in dict.fromkeys(r["group"] for r in rows):
        checks = [r for r in rows if r["group"] == group]
        total = sum(r["seconds"] for r in checks)
        bars += f'<tr class="group"><th colspan="3">{group}</th><td>{total:.2f} s</td></tr>'
        for r in checks:
            percent = r["seconds"] * 100 / slowest
            label = "Pass" if r["ok"] else "Fail"
            bars += f'''<tr><td>{link(out / r["log"], r["name"])}</td>
            <td class="bar"><i style="width:{percent:.2f}%"></i></td>
            <td class="{label}">{label}</td><td>{r["seconds"]:.2f} s</td></tr>'''
    extra = ""
    if (c := data.get("coverage")):
        extra += f'''<h2>From model to scenarios</h2>
        <p>{c["states"]:,} reachable states &middot; {c["edges"]:,} labeled edges &middot;
        {c["schedules"]:,} distinct schedules in two modes &middot; {c["directed"]} directed
        cases &middot; {c["witnesses"]} counterexamples</p>
        <p>{link(out / "cases.json", f'{c["total"]:,} generated inputs')}
        &nbsp; {link(out / "origins.json", "Source edges")}</p>'''
        for name, seconds in c["seconds"].items():
            extra += link(out / f"{name}.log", f"{name} · {seconds:.2f} s") + " &nbsp; "
    if data.get("mutations"):
        extra += "<h2>Mutation results</h2><ul>"
        for m in data["mutations"]:
            log = out / "mutations" / m["name"] / "cargo.log"
            extra += f'<li>{link(log, m["name"])} · {escape(m["outcome"])} · {m["seconds"]:.2f} s</li>'
        extra += "</ul>"
    for path, title in [("loopback.trace", "Loopback trace"), ("regtest/node.trace", "Node trace")]:
        if (ROOT / out / path).is_file():
            extra += f'<p>{link(out / path, title)}</p>'
    revision = data["head"][:12] + (" + local changes" if data["dirty"] else "")
    if not data["stable"]:
        revision += " · inputs changed during this run"
    return f'''<!doctype html>
<html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width">
<title>{prop["id"]} · Crosslink verification</title>
<style>
*{{box-sizing:border-box}}body{{background:#eef2f4;color:#172b3a;font:16px/1.55 system-ui;margin:0}}
main{{margin:32px auto;max-width:980px;background:white;padding:clamp(16px,5vw,54px)}}
header{{display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap}}
small{{letter-spacing:.07em;text-transform:uppercase;color:#456276;font-weight:650}}
h1{{font-size:clamp(24px,4vw,38px);line-height:1.2;margin:.4em 0}}h2{{margin:1.6em 0 .5em;font-size:21px}}
strong{{color:{color};font-size:24px}}a{{color:#005c83;text-underline-offset:3px}}
table{{width:100%;border-collapse:collapse;font-size:14px}}td,th{{padding:8px 6px;text-align:left}}
td:last-child{{text-align:right;white-space:nowrap;font-variant-numeric:tabular-nums}}
.group{{background:#eaf1f6;font-weight:bold}}i{{display:block;min-width:2px;height:9px;background:#147b81}}
.bar{{width:28%}}.Pass{{color:#126346}}.Fail{{color:#ad362f;font-weight:bold}}
ol li{{margin-bottom:12px}}ol a{{font-weight:650;overflow-wrap:anywhere}}
nav{{display:flex;flex-wrap:wrap;gap:8px 18px}}footer{{font-size:13px;margin-top:2em;color:#496272}}
@media(max-width:580px){{.bar{{width:1%}}td,th{{padding:6px 3px}}}}
</style><main>
<header><div><small>Crosslink / {prop["id"]} / {prop["category"]}</small>
<h1>{escape(prop["title"])}</h1></div><strong>{status} · {data["seconds"]:.2f} s</strong></header>
<p>{escape(prop["requirement"])}</p>
<small>Local advisory run · {data["tier"]} · {data["started"]}</small>
<h2>Required human review</h2>
<p>An engineer must compare each file in the current registry with the intended behaviour.
Automated checks cannot establish that the specification captures that intent.</p>
<ol>{review}</ol>
<h2>Elapsed time by check</h2><p>Each check links to its log. Times include process startup
and any Cargo work. The longest check sets the bar scale.</p><table>{bars}</table>
{extra}
<h2>Scope</h2><p>{escape(prop["proof"])} {escape(prop["limitation"])}</p>
<ul>{details(prop["assumptions"])}</ul><h2>Source and evidence</h2><nav>{sources}</nav>
<footer>{escape(revision)} · {escape(data["cargo"])} · Python {data["python"]} ·
{link(out / "results.json", "Run metadata")} · {link("formal/properties.toml", "Registry")}
</footer></main></html>'''


if __name__ == "__main__":
    from verify import registry

    data = json.loads((DEST / "results.json").read_text())
    current = registry()[data["property"]["id"]]
    (DEST / "index.html").write_text(render(data, current))
