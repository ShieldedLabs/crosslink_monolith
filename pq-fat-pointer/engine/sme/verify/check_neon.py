#!/usr/bin/env python3
"""Check expanded Apple NEON fixed-image BLAKE3 assembly. See check_neon.md."""

import argparse
import ast
import re
from functools import cache
from pathlib import Path

from check_stream import Expressions, canonical, require


@cache
def repair(k, shift):
    """One pair of lanes. Rotations and SLI only select bits, so check a basis."""
    require(0 < k < 32 and 0 < shift < 32, "invalid shift")
    mask = (1 << 32) - 1
    for bit in range(64):
        word = 1 << bit
        rotated = (word >> k) | (word << (64 - k))
        for offset in (0, 32):
            original = (word >> offset) & mask
            keep = (rotated >> offset) & ((1 << shift) - 1)
            got = keep | ((original << shift) & mask)
            want = (original >> k) | ((original << (32 - k)) & mask)
            require(got == want, f"cross-lane rotation k={k} shift={shift}")


def transpose(code, regs):
    while code[0].startswith(("trn", "zip")):
        op = code.pop(0)
        m = re.fullmatch(r"(trn[12]\.4s|zip[12]\.2d)v(\d+),v(\d+),v(\d+)", op)
        require(m, op)
        instr, d, x, y = m.groups()
        left, right = regs[int(x)], regs[int(y)]
        i = int(instr[3]) - 1
        if instr.startswith("trn"):
            row = [left[i], right[i], left[i + 2], right[i + 2]]
        else:
            row = left[2 * i:2 * i + 2] + right[2 * i:2 * i + 2]
        regs[int(d)] = row


def check(code, mask_reg):
    code = code.copy()

    def take(pattern):
        op = code.pop(0)
        match = re.fullmatch(pattern, op)
        require(match, f"expected {pattern}, found {op}")
        return match.groups()

    def exact(expected):
        take(re.escape(expected))

    group, = take(r"(\w+):")
    rows, = take(r"movx9,(x\d+)")
    stride, = take(r"addx10,x9,(x\d+)")
    exact(f"addx11,x10,{stride}")
    exact(f"addx12,x11,{stride}")
    blocks, = take(r"movx13,(x\d+)")
    init, = take(r"movx15,(x\d+)")
    for i in range(8):
        exact(f"ld1r.4s{{v{i}}},[x15],#4")
    block, = take(r"(\w+):")
    regs = {}
    for j in (0, 8):
        for i in range(4):
            x, y = map(int, take(r"ldpq(\d+),q(\d+),\[x" + str(9 + i) + r"\],#32"))
            regs[x] = [(i, j + w) for w in range(4)]
            regs[y] = [(i, j + 4 + w) for w in range(4)]
    transpose(code, regs)
    require(min(regs) >= 8, "input transpose overwrote chaining state")
    for j in range(16):
        require(regs[16 + j] == [(r, j) for r in range(4)], f"message word {j}")
    scratch, = take(r"stpq30,q31,\[(x\d+)\]")
    exact(f"ldrq30,[{mask_reg}]")
    exact(f"addx15,{init},#32")
    for i in range(8, 12):
        exact(f"ld1r.4s{{v{i}}},[x15],#4")
    for op in ("movi.4sv12,#0", "movi.4sv13,#0", "movi.4sv14,#64", "movw14,#16", f"cmpx13,{blocks}"):
        exact(op)
    first, = take(r"cselw14,w(\d+),w14,eq")
    for op in ("addw15,w14,#10", "cmpx13,#1", "cselw14,w15,w14,eq", "dup.4sv15,w14"):
        exact(op)

    expr = Expressions()
    expected = canonical(expr)
    state = list(range(30)) + [None, None]
    pending = {}
    while code[0] != "eor.16bv0,v0,v8":
        op = code[0]
        if op in (f"ldrq31,[{scratch}]", f"ldrq31,[{scratch},#16]"):
            state[31] = 31 if "#16" in code.pop(0) else 30
        elif op.startswith("add"):
            d, a, b = map(int, take(r"add\.4sv(\d+),v(\d+),v(\d+)"))
            require(d < 16 and state[a] is not None and state[b] is not None, op)
            state[d] = expr.add(state[a], state[b])
        elif op.startswith("eor.16bv31"):
            b, c = map(int, take(r"eor\.16bv31,v(\d+),v(\d+)"))
            k, = take(fr"xar\.2dv{b},v{b},v{c},#(\d+)")
            shift, = take(fr"sli\.4sv{b},v31,#(\d+)")
            require(b in range(4, 8) and c in range(8, 12), op)
            repair(int(k), int(shift))
            state[b] = expr.xar(state[b], state[c], int(k))
            state[31] = None
        elif op.startswith("eor"):
            d, a = map(int, take(r"eor\.16bv(\d+),v\1,v(\d+)"))
            require(12 <= d < 16 and 0 <= a < 4 and d not in pending, op)
            pending[d] = (state[d], state[a])
            state[d] = None
        else:
            if op.startswith("tbl"):
                d, = take(r"tbl\.16bv(\d+),\{v\1\},v30")
                rotation = 8
            else:
                d, = take(r"rev32\.8hv(\d+),v\1")
                rotation = 16
            state[int(d)] = expr.xar(*pending.pop(int(d)), rotation)
    require(not pending and state[:30] == expected[:30], "noncanonical compression")
    for i in range(8):
        exact(f"eor.16bv{i},v{i},v{i + 8}")
    exact("subsx13,x13,#1")
    exact(f"b.ne{block}")

    regs = {j: [(r, j) for r in range(4)] for j in range(8)}
    transpose(code, regs)
    stored = []
    for _ in range(4):
        x, y, dest = take(r"stpq(\d+),q(\d+),\[(x\d+)\],#32")
        if not stored:
            out = dest
        require(dest == out, "inconsistent output pointer")
        stored.extend(regs[int(x)] + regs[int(y)])
    require(stored == [(r, j) for r in range(4) for j in range(8)], "digest order")
    exact(f"add{rows},{rows},{stride},lsl#2")
    groups, = take(r"subsx(\d+),x\1,#1")
    exact(f"b.ne{group}")
    require(not code and block != group, "loop shape")
    args = [mask_reg, rows, stride, blocks, init, "x" + first, scratch, out, "x" + groups]
    require(len(set(args)) == len(args), "aliased operands")
    require(set(args).isdisjoint({f"x{n}" for n in range(9, 16)}), "aliased scratch register")


def extract(text):
    require(text.count("; InlineAsm Start") == text.count("; InlineAsm End") == 1,
            "give the isolated NEON kernel assembly")
    prefix, tail = text.split("; InlineAsm Start")
    body, suffix = tail.split("; InlineAsm End")
    reg, label = re.findall(r"add\s+(x\d+),\s*\1,\s*(\w[\w.]+)@PAGEOFF", prefix)[-1]
    literal = suffix.split(label + ":")[1].strip().splitlines()[0].split(".ascii", 1)[1].strip()
    indices = ast.literal_eval("b" + literal)
    require(indices == bytes(4 * (i // 4) + (i + 1) % 4 for i in range(16)), "ROR8 table")
    return ["".join(line.split()) for line in body.splitlines() if line.strip()], reg


def mutations(code, mask):
    for pattern, replacement in (
        ("#32", "#16"),
        (r"^trn1\.4sv8,v16,v17$", "trn1.4sv8,v17,v16"),
        (r"^addw15,w14,#10$", "addw15,w14,#8"),
        (r"^add\.4sv0,v0,v16$", "add.4sv0,v0,v17"),
        (r"^xar\.2dv4,v4,v8,#12$", "xar.2dv4,v4,v8,#11"),
        (r"^sli\.4sv4,v31,#20$", "sli.4sv4,v31,#19"),
        (r"^(ldrq31,\[x\d+),#16\]$", r"\1]"),
        (r"^eor\.16bv0,v0,v8$", "eor.16bv0,v0,v9"),
        (r"^stpq0,q4,", "stpq1,q4,"),
    ):
        altered = code.copy()
        i = next(i for i, op in enumerate(code) if re.search(pattern, op))
        altered[i] = re.sub(pattern, replacement, code[i])
        try:
            check(altered, mask)
        except (ValueError, KeyError, IndexError):
            continue
        raise ValueError(f"missed mutation {replacement}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("assembly", type=Path, nargs="+")
    for path in parser.parse_args().assembly:
        kernel = extract(path.read_text())
        check(*kernel)
        mutations(*kernel)
        print(f"{path}: lane repair, 64 words, seven rounds and four digests agree. Nine mutations rejected.")
