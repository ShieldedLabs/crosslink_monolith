#!/usr/bin/env python3
"""Check a rustc-expanded Apple streaming BLAKE3 kernel. See check_stream.md."""

import argparse
import re
from itertools import chain
from pathlib import Path


def require(condition, what):
    if not condition:
        raise ValueError(what)


class Expressions:
    """Intern expressions so comparisons never expand a shared subtree twice."""

    def __init__(self):
        # 0..15 are arbitrary input state words, 16..31 are message words.
        self.nodes = {}
        self.sums = {}

    def intern(self, op, *args):
        return self.nodes.setdefault((op, *args), 32 + len(self.nodes))

    def add(self, x, y):
        # Associative and commutative, including multiplicity, modulo 2**32.
        terms = tuple(sorted(self.sums.get(x, (x,)) + self.sums.get(y, (y,))))
        z = self.intern("add", *terms)
        self.sums[z] = terms
        return z

    def xar(self, x, y, rotation):
        return self.intern("rotate_right_xor", x, y, rotation)


def canonical(expr):
    """BLAKE3 compress, before the final feed-forward XOR."""
    v = list(range(16))
    msg = list(range(16, 32))

    def g(a, b, c, d, x, y):
        for w, r, s in ((x, 16, 12), (y, 8, 7)):
            v[a] = expr.add(expr.add(v[a], v[b]), w)
            v[d] = expr.xar(v[d], v[a], r)
            v[c] = expr.add(v[c], v[d])
            v[b] = expr.xar(v[b], v[c], s)

    for _ in range(7):
        g(0, 4, 8, 12, msg[0], msg[1])
        g(1, 5, 9, 13, msg[2], msg[3])
        g(2, 6, 10, 14, msg[4], msg[5])
        g(3, 7, 11, 15, msg[6], msg[7])
        g(0, 5, 10, 15, msg[8], msg[9])
        g(1, 6, 11, 12, msg[10], msg[11])
        g(2, 7, 8, 13, msg[12], msg[13])
        g(3, 4, 9, 14, msg[14], msg[15])
        msg = [msg[i] for i in (2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8)]
    return v + list(range(16, 32))


def transpose(code, regs):
    """Each register holds 16 labeled words. Read all sources before writing."""
    while code[0].startswith("zip"):
        op = code.pop(0)
        if m := re.fullmatch(r"zip([12])z(\d+)\.s,z(\d+)\.s,z(\d+)\.s", op):
            part, d, x, y = map(int, m.groups())
            interleaved = list(chain.from_iterable(zip(regs[x], regs[y])))
            regs[d] = interleaved[16 * (part - 1):16 * part]
        elif m := re.fullmatch(r"zip\{z(\d+)\.s-z(\d+)\.s\},\{z(\d+)\.s-z(\d+)\.s\}", op):
            d, end, x, last = map(int, m.groups())
            require(end == d + 3 and last == x + 3, op)
            interleaved = list(chain.from_iterable(zip(*(regs[x + i] for i in range(4)))))
            for i in range(4):
                regs[d + i] = interleaved[16 * i:16 * (i + 1)]
        elif m := re.fullmatch(r"zip\{z(\d+)\.q,z(\d+)\.q\},z(\d+)\.q,z(\d+)\.q", op):
            d, end, x, y = map(int, m.groups())
            require(end == d + 1, op)
            interleaved = []
            for i in range(0, 16, 4):
                interleaved.extend(regs[x][i:i + 4])
                interleaved.extend(regs[y][i:i + 4])
            regs[d], regs[end] = interleaved[:16], interleaved[16:]
        else:
            raise ValueError(f"unexpected transpose instruction {op}")


def check(code):
    code = code.copy()

    def take(pattern):
        actual = code.pop(0)
        match = re.fullmatch(pattern, actual)
        require(match, f"expected {pattern}, found {actual}")
        return match.groups()

    def exact(expected):
        take(re.escape(expected))

    svl, = take(r"rdsvl(x\d+),#1")
    exact(f"cmp{svl},#64")
    end, = take(r"b\.ne(\w+)")
    exact("smstartsm")
    exact("ptruep0.s")
    group, = take(r"(\w+):")
    init, = take(r"ld1rw\{z0\.s\},p0/z,\[(x\d+)\]")
    for i in range(1, 8):
        exact(f"ld1rw{{z{i}.s}},p0/z,[{init},#{4*i}]")
    rows, = take(r"movx9,(x\d+)")
    blocks, = take(r"movx10,(x\d+)")
    block, = take(r"(\w+):")
    exact("movx11,x9")
    regs = {}
    for row in range(16):
        d, = take(r"ld1w\{z(\d+)\.s\},p0/z,\[x11\]")
        require(8 <= int(d) < 32 and int(d) not in regs, "input register overlap")
        regs[int(d)] = [(row, j) for j in range(16)]
        if row == 0:
            stride, = take(r"addx11,x11,(x\d+)")
        else:
            exact(f"addx11,x11,{stride}")
    transpose(code, regs)
    for j in range(16):
        require(regs[16 + j] == [(r, j) for r in range(16)], f"message word {j}")
    require(min(regs) >= 8, "input transpose overwrote chaining state")

    for i in range(8, 12):
        exact(f"ld1rw{{z{i}.s}},p0/z,[{init},#{4*i}]")
    for op in ("movz12.s,#0", "movz13.s,#0", "movz14.s,#64", "movw12,#16", f"cmpx10,{blocks}"):
        exact(op)
    first, = take(r"cselw12,w(\d+),w12,eq")
    for op in ("addw13,w12,#10", "cmpx10,#1", "cselw12,w13,w12,eq", "movz15.s,w12"):
        exact(op)

    # All 16 lanes now obey the same scalar program, with independent inputs.
    expr = Expressions()
    expected = canonical(expr)
    state = list(range(32))
    for _ in range(560):
        if code[0].startswith("add"):
            d, x, y = map(int, take(r"addz(\d+)\.s,z(\d+)\.s,z(\d+)\.s"))
            state[d] = expr.add(state[x], state[y])
        else:
            d, x, y, rot = map(int, take(r"xarz(\d+)\.s,z(\d+)\.s,z(\d+)\.s,#(\d+)"))
            state[d] = expr.xar(state[x], state[y], rot)
    require(state == expected, "compression arithmetic differs from canonical BLAKE3")
    for i in range(8):
        exact(f"eorz{i}.d,z{i}.d,z{i+8}.d")
    exact("addx9,x9,#64")
    exact("subsx10,x10,#1")
    exact(f"b.ne{block}")

    regs = {j: [(r, j) for r in range(16)] for j in range(8)}
    transpose(code, regs)
    stored = []
    for i in range(8):
        if i == 0:
            d, out = take(r"st1w\{z(\d+)\.s\},p0,\[(x\d+)\]")
        else:
            d, = take(r"st1w\{z(\d+)\.s\},p0,\[" + out + f",#{i},mulvl" + r"\]")
        stored.extend(regs[int(d)])
    require(stored == [(r, j) for r in range(16) for j in range(8)], "digest order")
    exact(f"add{rows},{rows},{stride},lsl#4")
    exact(f"add{out},{out},#512")
    groups, = take(r"subsx(\d+),x\1,#1")
    exact(f"b.ne{group}")
    exact("smstopsm")
    exact(end + ":")
    require(not code, "trailing kernel instructions")
    inputs = [svl, init, rows, blocks, stride, "x" + first, out, "x" + groups]
    require(len(set(inputs)) == len(inputs), "aliased operands")
    require(set(inputs).isdisjoint({"x9", "x10", "x11", "x12", "x13"}), "aliased scratch")
    require(len({group, block, end}) == 3, "aliased loop labels")


def extract(text):
    lines = ["".join(line.split()) for line in text.splitlines() if line.strip()]
    require(lines.count("smstartsm") == lines.count("smstopsm") == 1,
            "expected exactly one streaming kernel in the assembly file")
    return lines[lines.index("smstartsm") - 3:lines.index("smstopsm") + 2]


def negative_controls(code):
    def reject(mutant, name):
        try:
            check(mutant)
        except (ValueError, KeyError, IndexError):
            return
        raise ValueError(f"missed negative control {name}")

    loads = [i for i, op in enumerate(code) if op.startswith("ld1w{")]
    stores = [i for i, op in enumerate(code) if op.startswith("st1w{")]
    for a, b, name in ((loads[0], loads[-1], "row swap"), (stores[0], stores[1], "digest swap")):
        mutant = code.copy()
        mutant[a], mutant[b] = (code[b].split("}")[0] + "}" + code[a].split("}")[1],
                                code[a].split("}")[0] + "}" + code[b].split("}")[1])
        reject(mutant, name)
    mutant = code.copy()
    del mutant[next(i for i, op in enumerate(code) if op.startswith("zip"))]
    reject(mutant, "missing input permutation")
    for pattern, replacement, name in (
        (r"^cmpx(\d+),#64$", r"cmpx\1,#32", "SVL"),
        (r"^addw13,w12,#10$", "addw13,w12,#8", "final flags"),
        (r"^(addz0\.s,z0\.s,)z16\.s$", r"\g<1>z17.s", "message word"),
        (r"^(xar.*)#12$", r"\g<1>#13", "rotation"),
        (r"^cselw12,w\d+,w12,eq$", "cselw12,w12,w12,eq", "first flags overlap"),
        (r"^eorz0\.d,z0\.d,z8\.d$", "eorz0.d,z0.d,z9.d", "feed-forward"),
        (r"^addx9,x9,#64$", "addx9,x9,#32", "block stride"),
    ):
        mutant = code.copy()
        i = next(k for k, op in enumerate(code) if re.fullmatch(pattern, op))
        mutant[i] = re.sub(pattern, replacement, code[i])
        reject(mutant, name)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("assembly", type=Path, nargs="+")
    for path in parser.parse_args().assembly:
        program = extract(path.read_text())
        check(program)
        negative_controls(program)
        print(f"{path}: BLAKE3 schedule, 256 input words and 128 digest words agree. Ten mutations rejected.")
