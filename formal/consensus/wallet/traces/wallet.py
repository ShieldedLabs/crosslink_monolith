"""Join the wallet scenario's in-process RPC results, service reads and writer publications."""

import json
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[2] / "fork_choice/traces"))
from participation import HASH, history
from replay import storage_rows

STATUS = {"Finalized": "Final", "NotYetFinalized": "Confirmed", "CantBeFinalized": "OffBest"}
TIPS = {
    "getbestblockhash": ("BestTip", False),
    "getbestblockheightandhash": ("BestTip", True),
    "get_tfl_final_block_hash": ("FinalTip", False),
    "get_tfl_final_block_height_and_hash": ("FinalTip", True),
}
READS = {
    "get_tfl_block_finality_from_hash": "Block",
    "get_tfl_tx_finality_from_hash": "Tx",
    "notify_tfl_block_becomes_final_by_hash": "Block",
    "notify_tfl_tx_becomes_final_by_hash": "Tx",
}


def identity(value):
    if not isinstance(value, str) or not re.fullmatch(HASH, value):
        raise ValueError(f"invalid identity {value!r}")
    return value


def number(value):
    if type(value) is not int or not 0 <= value < 2**31 - 1:
        raise ValueError(f"height or depth outside replay range {value!r}")
    return value


def decimal(text):
    if not re.fullmatch(r"0|[1-9][0-9]*", text):
        raise ValueError(f"invalid number {text!r}")
    return number(int(text))


def point(token, heights):
    if token == "-":
        return token
    h, block = token.split(":")
    if heights.get(identity(block)) != decimal(h):
        raise ValueError("point does not name a known block at this height")
    return block


def lookup(fields, heights):
    kind, query, tip, marker, height, *rest = fields
    if kind == "Block":
        tip = point(tip, heights)
        depth, (status,) = 0, rest
    else:
        tip = identity(tip)
        count, status = rest
        if (count == "-") != (height == "-"):
            raise ValueError("missing mined height or depth")
        depth = 0 if count == "-" else decimal(count)
    if marker != "unread":
        marker = point(marker, heights)
    if status not in STATUS and status != "None":
        raise ValueError("unknown service status")
    return dict(kind=kind, query=identity(query), tip=tip, marker=marker,
                position=0 if height == "-" else decimal(height) + 1,
                depth=depth, answer=STATUS.get(status, "NoBlock"))


def tip_result(method, value):
    kind, with_height = TIPS[method]
    height = 0
    if value is None and kind == "FinalTip":
        block = "-"
    elif not with_height:
        block = identity(value)
    else:
        if not isinstance(value, dict) or set(value) != {"hash", "height"}:
            raise ValueError("bad tip object")
        raw = value["hash"]
        if (not isinstance(raw, list) or len(raw) != 32
                or not all(type(b) is int and 0 <= b <= 255 for b in raw)):
            raise ValueError("bad tip bytes")
        # The height-and-hash method serializes internal bytes. Hash-only
        # RPCs, the writer and the state service use display order.
        block = bytes(reversed(raw)).hex()
        height = number(value["height"]) + 1
    return dict(kind=kind, withHeight=with_height, hash=block, position=height)


def rpc(line, read):
    _, method, args, reply = line.split(" ", 3)
    params, value = json.loads(args), json.loads(reply)
    if method in TIPS and params == [] and read is None:
        return tip_result(method, value)
    if not isinstance(params, list) or len(params) != 1:
        raise ValueError("wrong RPC arguments")
    query = identity(params[0])
    if method == "getblockheader" and read is None:
        if not isinstance(value, list) or len(value) != 3:
            raise ValueError("bad header fields")
        return dict(kind="Header", query=query, hash=identity(value[0]),
                    position=number(value[1]) + 1, depth=number(value[2]))
    if not read or READS.get(method) != read["kind"] or query != read["query"]:
        raise ValueError("RPC did not match the state read")
    if value is not None and (not isinstance(value, str) or value not in STATUS):
        raise ValueError("unknown RPC status")
    return dict(read, reply=STATUS.get(value, "NoBlock"), notify=method.startswith("notify_"))


def wallet_rows(text, finality, storage):
    """One run from genesis, serial queries except for an explicit overlapping Tx read."""
    if not text.startswith("Wallet 1\n") or not text.endswith("\n"):
        raise ValueError("bad wallet header or unfinished row")
    events = history(finality, require_decision=False)
    if not events[0]["boot"] or events[0]["fin"] != "-" or any(e["boot"] for e in events[1:]):
        raise ValueError("expected one boot before the first marker")
    commits = iter(e for e in events if e["commit"])
    views = [dict(best=events[0]["best"], fin="-")]
    heights = {views[0]["best"][0]: 0}
    locations, pending, rows, changes = {}, {}, [], []
    read = None
    for n, line in enumerate(text.splitlines()[1:], 2):
        kind, *fields = line.split()
        if read and kind != "Rpc":
            raise ValueError(f"missing response before line {n}")
        if kind == "Commit":
            child, parent, txids = fields
            event = next(commits, None)
            if not event or event["args"][:2] != [child, parent]:
                raise ValueError("writer and wallet admissions differ")
            heights[child] = heights[parent] + 1
            for tx in txids.split(","):
                blocks = locations.setdefault(identity(tx), [])
                if child in blocks:
                    raise ValueError("duplicate transaction in one block")
                blocks.append(child)
            best, fin = event["best"], event["fin"]
            if fin != "-" and fin not in best:
                raise ValueError("writer violates F1")
            if fin != views[-1]["fin"]:
                changes.append(fin)
            views.append(dict(best=best, fin=fin))
        elif kind == "BeginTx":
            params = json.loads(line.removeprefix("BeginTx "))
            if not isinstance(params, list) or len(params) != 1 or pending:
                raise ValueError("unexpected parallel read")
            pending[identity(params[0])] = len(views) - 1
        elif kind in {"Block", "Tx"}:
            read = lookup([kind, *fields], heights)
        elif kind == "Rpc":
            r = rpc(line, read)
            read = None
            start = len(views) - 1
            if r["kind"] == "Tx":
                start = pending.pop(r["query"], start)
                r["blocks"] = locations.get(r["query"], []).copy()
            rows.append(dict(r, during=views[start:], line=n))
        else:
            raise ValueError(f"unknown wallet record at line {n}")
    if not rows or read or pending or next(commits, None):
        raise ValueError("incomplete capture")
    durable = storage_rows(storage)
    if [r["marker"] for r in durable if r["event"] == "Load"] != ["-"]:
        raise ValueError("incompatible storage history")
    for event in ("Cache", "Notify"):
        if [point(r["marker"], heights) for r in durable if r["event"] == event] != changes:
            raise ValueError(f"{event} history differs from the writer")
    return rows, durable
