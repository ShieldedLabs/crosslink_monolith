"""Read the design decisions from the versioned review brief and bind them to the register."""
from __future__ import annotations

from pathlib import Path
import re

SOURCE = Path(__file__).resolve().parents[1] / "REVIEW.md"
LINK = re.compile(r"\[([A-Z]+-[0-9]{2})\]\(https://blincs-prover-notes\.charmingblueberry4096"
                  r"\.chatgpt\.site/verification/#question/([A-Z]+-[0-9]{2})\)")


def decisions(report: dict, source: Path = SOURCE) -> list[dict]:
    text = source.read_text()
    start = text.index("## Read these questions first")
    stop = text.index("## How the original Lean results fit", start)
    rows = [row for row in text[start:stop].splitlines() if row.startswith("|")]
    if rows[:2] != ["| Decision | Recommendation | Primary review |", "| --- | --- | --- |"]:
        raise ValueError("Missing review decision headers")
    questions, referenced = set(), set()
    result = []
    for row in rows[2:]:
        question, advice, links = row.strip("|").split(" | ")
        question, advice = question.strip(), advice.strip()
        matches = LINK.findall(links)
        codes = [code for code, _ in matches]
        if (not question.endswith("?") or question in questions or not advice or advice.count("`") % 2
                or not codes or len(set(codes)) != len(codes) or links.count("#question/") != len(codes)
                or any(code != destination or code not in report["packets"] for code, destination in matches)):
            raise ValueError("Invalid review decision " + question)
        questions.add(question)
        referenced.update(codes)
        result.append({"question": question, "recommendation": advice, "codes": codes})
    missing = {key for key, p in report["packets"].items() if p["formal"] == "open"} - referenced
    if not result or missing:
        raise ValueError(f"Open goals missing from the design brief {sorted(missing)}")
    return result
