"""Inspect candidate PoW and BFT pointer roots. These local roots are not consensus fields."""

import argparse
from dataclasses import dataclass
import json
from pathlib import Path
import re
import sys

from merkle import Tree

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1] / "fork_choice/traces"))
from participation import HASH, history


def split_pointer(text):
    if text == "-":
        return "-", None, None
    match = re.fullmatch(rf"({HASH}):(0|[1-9][0-9]*):(0|[1-9][0-9]*):({HASH})", text)
    if not match:
        raise ValueError("missing or invalid pointer")
    target, height, round_number, digest = match.groups()
    if int(height) >= 2**64 or int(round_number) >= 2**31:
        raise ValueError("invalid vote height or round")
    return target, int(height), bytes.fromhex(digest)


@dataclass(frozen=True)
class Tip:
    height: int
    identity: str
    pointer: str
    tree: Tree

    def report(self):
        return dict(height=self.height, block=self.identity, leaves=self.tree.count, root=self.tree.root())


class Roots:
    """Retain a separate frontier per observed PoW branch, indexed by block hash."""

    def __init__(self):
        self.pow = {}
        self.previous = {}
        self.decisions = {}
        self.bft = None
        self.best = self.fin = None

    def boot(self, tip, height, pointer):
        if not self.pow:
            if height or pointer != "-":
                raise ValueError("start capture at PoW genesis")
            self.pow[tip] = Tip(0, tip, "-", Tree("PoW"))
        node = self.pow[tip]
        if (node.height, node.pointer) != (height, pointer):
            raise ValueError("restarted tip differs from original block")
        self.best = node

    def commit(self, height, child, parent, pointer, best):
        prev = self.pow[parent]
        if height != prev.height + 1 or self.previous.setdefault(child, parent) != parent:
            raise ValueError("wrong parent or height")
        tree = prev.tree
        target, level, digest = split_pointer(pointer)
        if pointer != prev.pointer:
            if digest is None or target == split_pointer(prev.pointer)[0]:
                raise ValueError("null regression or changed certificate in a repeated run")
            if self.decisions.get(level, (None,))[0] != target:
                raise ValueError("unresolved PoW citation")
            tree = tree.append(digest)
        node = Tip(height, child, pointer, tree)
        if self.pow.setdefault(child, node) != node:
            raise ValueError("changed PoW decision on replay")
        self.best = self.pow[best]

    def decide(self, height, tfc, snapshot, pointer):
        target, level, digest = split_pointer(pointer)
        if self.decisions.setdefault(height, (tfc, snapshot, pointer)) != (tfc, snapshot, pointer):
            raise ValueError("changed TFC, snapshot or parent certificate on replay")
        if height == 0:
            if self.bft is not None or pointer != "-":
                raise ValueError("wrong BFT genesis")
            tree = Tree("BFT")
        else:
            if (not self.bft or self.bft.height + 1 != height
                    or (level, target) != (height - 1, self.bft.identity)):
                raise ValueError("wrong BFT predecessor")
            # Follow the parent link. The certificate of height 1 is
            # determined by TFC 2. The genesis certificate is excluded.
            tree = self.bft.tree if level == 0 else self.bft.tree.append(digest)
        self.bft = Tip(height, tfc, pointer, tree)

    def report(self):
        return {name: tip.report() if tip else None for name, tip in
                (("PoW", self.best), ("finalized_PoW", self.fin), ("BFT", self.bft))}


def transitions(citations, finality):
    """Join two ordered writer streams. A cold capture must include genesis."""
    if not citations.startswith("Citation 1\n") or not citations.endswith("\n"):
        raise ValueError("bad citation header or incomplete record")
    writer = iter(e for e in history(finality, require_decision=False) if e["boot"] or e["commit"])
    roots = Roots()
    run = 0
    booted = False
    for line in citations.splitlines():
        tag, *fields = line.split()
        if tag == "Citation":
            if fields != ["1"] or run and not booted:
                raise ValueError("incomplete process")
            run += 1
            roots.bft = roots.best = roots.fin = None
            booted = False
            continue
        entry = None
        if tag in {"Commit", "Boot"}:
            entry = next(writer, None)
            if not entry or tag != entry["event"]:
                raise ValueError("missing or out-of-order PoW admission")
            if tag == "Boot":
                height, tip, owner, pointer = fields
                if booted or owner != tip or entry["best"][-1] != tip:
                    raise ValueError("wrong restored block")
                booted = True
                roots.boot(tip, int(height), pointer)
            else:
                height, child, parent, pointer, best = fields
                if not booted or entry["args"][:2] != [child, parent] or entry["best"][-1] != best:
                    raise ValueError("citation and writer select different blocks")
                roots.commit(int(height), child, parent, pointer, best)
            if entry["fin"] != "-" and entry["fin"] not in entry["best"]:
                raise ValueError("finalized root is off the selected chain")
            roots.fin = None if entry["fin"] == "-" else roots.pow[entry["fin"]]
        elif tag == "TFC":
            height, tfc, snapshot, pointer = fields
            if not all(re.fullmatch(HASH, h) for h in (tfc, snapshot)):
                raise ValueError("invalid TFC or snapshot")
            roots.decide(int(height), tfc, snapshot, pointer)
        elif tag not in {"Bound", "Stake", "Finality", "Withdrawal"}:
            raise ValueError(f"unexpected citation event {tag}")
        yield run, tag, fields, entry, roots
    if not booted or next(writer, None):
        raise ValueError("missing process or final admission")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("citations", type=Path, help="CITATION_TRACE file")
    parser.add_argument("finality", type=Path, help="BFT_FINALITY_TRACE from the same run")
    parser.add_argument("--history", action="store_true", help="include each change of tip")
    args = parser.parse_args()
    previous = None
    for process, kind, _, _, roots in transitions(args.citations.read_text(), args.finality.read_text()):
        if kind == "Boot" or kind in ("Commit", "TFC") and roots.best:
            current = roots.report()
            if args.history and (kind == "Boot" or current != previous):
                print(json.dumps(dict(process=process, event=kind, **current)))
            previous = current
    if not args.history:
        print(json.dumps(previous, indent=2))
