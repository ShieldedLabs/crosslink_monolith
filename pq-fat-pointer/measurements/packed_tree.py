"""Summarize one complete sequential 'packed prove' or 'batch prove' log in postorder.

The critical path assumes unlimited warm workers. The per-node logs omit
witness generation before Job.run, including the inner BLAKE3 proofs.
Parent times include checking their children. Estimates exclude transfer.
"""
from collections import defaultdict
from dataclasses import dataclass
import statistics
import sys


@dataclass
class Node:
    height: int
    seconds: float
    size: int
    path: float
    work: float


def read(lines):
    stack = []
    levels = defaultdict(list)
    seats = elapsed = size = None
    for line in lines:
        if line.startswith("seats="):
            summary = dict(kv.split("=") for kv in line.split())
            seats = int(summary["seats"])
            elapsed = float(summary["elapsed_s"])
            size = int(summary["proof_bytes"])
        if not line.startswith("kind=2 "):
            continue
        data = dict(kv.split("=") for kv in line.split())
        count = int(data["children"])
        if count not in (0, 2, 4, 8) or len(stack) < count:
            raise ValueError("invalid arity or missing proofs")
        children = []
        if count:
            children = stack[-count:]
            del stack[-count:]
            if len({child.height for child in children}) != 1:
                raise ValueError("expected a balanced roster tree")
        height = children[0].height + 1 if children else 0
        seconds = float(data["prove_s"]) + float(data["verify_ms"]) / 1000
        node = Node(height, seconds, int(data["bytes"]),
                    seconds + max((c.path for c in children), default=0),
                    seconds + sum(c.work for c in children))
        levels[height].append(node)
        stack.append(node)
    if len(stack) != 1 or seats is None or size != stack[0].size:
        raise ValueError("incomplete run or mismatched root")
    return seats, elapsed, levels, stack[0]


def report(lines):
    seats, elapsed, levels, root = read(lines)
    print(f"{seats} seats, {elapsed:.4f} s elapsed, {root.size} bytes")
    print("level  jobs  mean_s  max_s   sum_s   mean_bytes")
    for height, nodes in levels.items():
        t = [n.seconds for n in nodes]
        size = statistics.mean(n.size for n in nodes)
        print(f"{height:5} {len(nodes):5} {statistics.mean(t):7.3f} {max(t):6.3f} "
              f"{sum(t):7.2f} {size:12.0f}")
    print(f"{elapsed-root.work:.3f} s outside node timers, including witness preparation")
    print(f"{root.path:.3f} s optimistic critical path for recorded node times")
    if root.height and len(levels[root.height-1]) == 8:
        workers = levels[root.height-1]
        print(f"Eight serial subtrees in parallel plus root would take "
              f"{max(n.work for n in workers)+root.seconds:.3f} s on node timers alone")


if __name__ == "__main__":
    report(sys.stdin)
