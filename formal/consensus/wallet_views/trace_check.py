"""Check complete WL1/2 responses against separately supplied call-window views.

The authored fixture is synthetic, not a node capture. For real observations, collect
view identity, occurrence evidence, and reply from separate observation channels;
a match to an authored fixture does not establish production correspondence.
Input is one JSON object per line, in call order: {"during": [views],
"query": query, "reply": response}. A view has best (genesis-to-tip IDs), fin (an ID or
"-"), and txs (transaction IDs mapped to containing block IDs). The txs
must come from call-window evidence, independently of the query. A query has kind
("block" or "tx") and id. The reply has tip, fin, block, status, and depth.
Views within each call are in observation order.
"""

import json
import sys
from pathlib import Path


def fields(value, names):
    if not isinstance(value, dict) or set(value) != set(names):
        raise ValueError(f"expected fields {sorted(names)}")


def identity(value):
    if not isinstance(value, str) or not value or value == "-":
        raise ValueError("invalid block identity")
    return value


def transition(old, new):
    """A later view must preserve the old finalized prefix."""
    if old["best"][0] != new["best"][0]:
        raise ValueError("genesis changed during call")
    marker = old["fin"]
    if marker != "-":
        prefix = old["best"][:old["best"].index(marker) + 1]
        if (new["best"][:len(prefix)] != prefix or new["fin"] == "-" or
                new["best"].index(new["fin"]) < len(prefix) - 1):
            raise ValueError("final marker regressed")


def candidates(view, query):
    fields(view, ("best", "fin", "txs"))
    best, fin = view["best"], view["fin"]
    if not isinstance(best, list) or not best:
        raise ValueError("empty or invalid best chain")
    for block in best:
        identity(block)
    if fin != "-":
        identity(fin)
    if len(set(best)) != len(best) or (fin != "-" and fin not in best):
        raise ValueError("incoherent view")
    txs = view["txs"]
    if not isinstance(txs, dict):
        raise ValueError("invalid transaction evidence")
    for txid, occurrences in txs.items():
        identity(txid)
        if not isinstance(occurrences, list):
            raise ValueError("invalid occurrences")
        for occurrence in occurrences:
            identity(occurrence)
            if occurrence not in best:
                raise ValueError("transaction occurrence outside observed chain")
        if len(set(occurrences)) != len(occurrences):
            raise ValueError("duplicate occurrence")
    if not isinstance(query, dict):
        raise ValueError("invalid query")
    if query.get("kind") == "block":
        fields(query, ("kind", "id"))
        blocks = [identity(query["id"])]
    elif query.get("kind") == "tx":
        fields(query, ("kind", "id"))
        identity(query["id"])
        if query["id"] not in txs:
            raise ValueError("missing transaction evidence")
        occurrences = txs[query["id"]]
        blocks = [item for item in best if item in occurrences] or ["-"]
    else:
        raise ValueError("invalid query kind")

    replies = []
    for block in blocks:
        if block == "-":
            status, depth = "NoBlock", 0
        elif block not in best:
            status, depth = "OffBest", 0
        else:
            position = best.index(block)
            depth = len(best) - position
            status = "Final" if fin != "-" and position <= best.index(fin) else "Confirmed"
        replies.append(dict(tip=best[-1], fin=fin, block=block, status=status, depth=depth))
    return replies


def check_trace(rows):
    count = 0
    previous = None
    for number, row in enumerate(rows, 1):
        fields(row, ("during", "query", "reply"))
        during = row["during"]
        if not isinstance(during, list) or not during:
            raise ValueError(f"row {number}: empty call window")
        fields(row["reply"], ("tip", "fin", "block", "status", "depth"))
        reply = row["reply"]
        for key in ("tip", "fin", "block"):
            if reply[key] != "-":
                identity(reply[key])
        if (reply["tip"] == "-" or
                reply["status"] not in ("Final", "Confirmed", "OffBest", "NoBlock")):
            raise ValueError(f"row {number}: invalid reply")
        if type(reply["depth"]) is not int or reply["depth"] < 0:
            raise ValueError(f"row {number}: invalid depth")
        possible = [reply for view in during for reply in candidates(view, row["query"])]
        if previous is not None:
            transition(previous, during[0])
        for old, new in zip(during, during[1:]):
            transition(old, new)
        if row["reply"] not in possible:
            raise ValueError(f"row {number}: no coherent response in call window")
        previous = during[-1]
        count += 1
    if count == 0:
        raise ValueError("empty trace")
    return count


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: python trace_check.py JSONL_TRACE")
    with Path(sys.argv[1]).open(encoding="utf-8") as source:
        print(f"checked {check_trace(json.loads(line) for line in source)} responses")
