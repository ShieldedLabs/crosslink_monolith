"""Conservative adapter from the in-process Wallet 1 capture to WL1/2 evidence.

Takes *in-memory* capture text only; never reads a path, runs a node, or creates
trace_check.check_trace rows. The current status RPC returns an enum, not a
complete reply. Consequently every successfully parsed status call remains
inconclusive for complete-response correspondence. Missing evidence is explicit.
"""

from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT))
from formal.consensus.wallet.traces.wallet import wallet_rows


MISSING_REPLY = ("reply.tip", "reply.fin", "reply.block", "reply.depth")
MISSING_WINDOW = ("window.invocation_and_completion", "window.per_view_tx_occurrences")
STATUS_KINDS = {"Block": "block", "Tx": "tx"}


def adapt_row(row):
    """Preserve recorded observations without upgrading service probes to RPC fields."""
    if row["kind"] not in STATUS_KINDS:
        return {"outcome": "not-status-call", "kind": row["kind"],
                "missing": ["single_complete_status_response"], "checker_row": None}

    rpc_status, read_status = row["reply"], row["answer"]
    observed = {"rpc": {"status": rpc_status},
                "service": {"status": read_status, "tip": row["tip"],
                            "recorded_height_plus_one": row["position"]}}
    # `unread` is a tracing sentinel, not an absent final marker.
    if row["marker"] != "unread":
        observed["service"]["fin"] = row["marker"]
    if row["kind"] == "Tx":
        # The mined read has a real service confirmation count. A negative
        # lookup's zero is parser bookkeeping, not an RPC depth response.
        if row["position"]:
            observed["service"]["depth"] = row["depth"]
        # These IDs came from Commit's txid list, not the query result. Do
        # not select a containing block by height, tip or list order.
        observed["writer"] = {"committed_occurrence_ids": list(row["blocks"])}
    missing = list(MISSING_REPLY + MISSING_WINDOW)
    if row["marker"] == "unread":
        missing.append("service.fin")
    return {"outcome": "inconclusive" if rpc_status == read_status else "observed-disagreement",
            "query": {"kind": STATUS_KINDS[row["kind"]], "id": row["query"]},
            "notify": row["notify"], "observed": observed,
            "missing": missing, "checker_row": None}


def adapt_capture(wallet_text, finality_text, storage_text):
    """Validate an in-memory Wallet 1 capture with its writer/storage companions.

    Incomplete/mismatched captures remain inconclusive; there is no permissive
    fallback that fills absent fields or silently accepts a partial window.
    """
    if any(not isinstance(text, str) for text in
           (wallet_text, finality_text, storage_text)):
        return {"outcome": "inconclusive", "reason": "capture-not-text",
                "missing": ["validated-wallet-writer-storage-capture"],
                "calls": [], "checker_rows": []}
    try:
        rows, _ = wallet_rows(wallet_text, finality_text, storage_text)
    except (ValueError, StopIteration, IndexError, KeyError) as error:
        return {"outcome": "inconclusive", "reason": "capture-incomplete-or-incompatible",
                "missing": ["validated-wallet-writer-storage-capture"],
                "calls": [], "checker_rows": [], "error_type": type(error).__name__}
    adapted = [adapt_row(row) for row in rows]
    if not any(row["kind"] in STATUS_KINDS for row in rows):
        return {"outcome": "inconclusive", "reason": "no-status-call",
                "missing": ["status-rpc-observation"], "calls": adapted, "checker_rows": []}
    mismatch = any(call["outcome"] == "observed-disagreement" for call in adapted)
    return {"outcome": "observed-disagreement" if mismatch else "inconclusive",
            "reason": "rpc-service-status-mismatch" if mismatch else "no-complete-status-response",
            "missing": list(MISSING_REPLY + MISSING_WINDOW),
            "calls": adapted, "checker_rows": []}
