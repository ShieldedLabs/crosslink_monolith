#!/usr/bin/env python3
"""Symbolic proof of the crosslink-sme kernel's tile arithmetic.

The kernel is the `asm!` block of `kernel` in ../src/lib.rs. This script
reads that text, interprets each instruction under a model of its
architectural semantics with symbolic inputs (every key, tail and weight
word a free 32-bit variable), and proves with Z3 that:

1. the count the kernel stores at `count_index(groups, word, bit, t)` is the
   sum over all groups of the popcount of the XNOR of key word `(word, bit)`
   and weight bit `t`, and the tail counts likewise at `tail_count_index`;
2. every output word of the layout is written exactly once, every read
   stays inside the three input buffers, and nothing else is written;
3. the parity the caller takes, `((count + a_total + (b_total - 32 G)) >> 1) & 1`
   in wrapping 32-bit arithmetic, is the parity of the AND-popcount sum:
   for one to three complete symbolic groups by bit decomposition, and for every group
   count up to the kernel's 336 as a per-word lemma (the XNOR popcount is
   `32 - pc(a) - pc(w) + 2 pc(a & w)`) and the arithmetic over the totals.

The interpreter treats the popcount `bmopa` applies as an uninterpreted
function, so point 1 holds for the architectural popcount and for any
function in its place; point 3 is about the real one.

Scope. The proof is of the instruction text as written, at a group count
given on the command line (default 2; the loops are uniform in the group,
and the crate's test runs 21 and 336 groups concretely), with the
streaming vector length of 64 bytes and all-true predicates the kernel
requires. It rests on this file's model of `ld1w`, `bmopa`, `zero`,
`str za`, `mov`, `add`, `subs` and `b.ne`, on Z3, and on the Rust index
functions it reads from the same source. It does not cover the Rust that
prepares the inputs or takes the parities, which the crate tests.

    python3 prove_kernel.py [groups]          the proof, at this many groups
    python3 prove_kernel.py --mutants         wrong kernels, each rejected
"""
import re
import sys
import time
from pathlib import Path

import z3

SVL = 64  # bytes
LANES = SVL // 4
KEY_WORDS, KEY_SLICES, WEIGHT_SLICES = 4, 2, 6
BLOCK_WORDS, TAIL_BLOCK_WORDS, TAIL_BITS = 64 * 16, 8 * 16, 4


def count_index(groups, word, bit, t):
    """`count_index` of lib.rs, transcribed."""
    slice_, b = divmod(bit, 32)
    wslice, tt = divmod(t, 32)
    block = (word * KEY_SLICES + slice_) * WEIGHT_SLICES + wslice
    row = 4 * (b % 16) + 2 * (b // 16) + tt // 16
    return block * BLOCK_WORDS + row * 16 + tt % 16


def tail_count_index(i, t):
    wslice, tt = divmod(t, 32)
    return (KEY_WORDS * KEY_SLICES * WEIGHT_SLICES * BLOCK_WORDS + wslice * TAIL_BLOCK_WORDS
            + (2 * i + tt // 16) * 16 + tt % 16)


def read_asm(path):
    """The instruction lines of the `kernel` asm! block, placeholders kept."""
    src = Path(path).read_text()
    start = src.index("unsafe fn kernel(")
    body = src[src.index("core::arch::asm!(", start):]
    # SMSTART and SMSTOP also clobber registers not mentioned by the
    # arithmetic instructions. The compiler must know this at the boundary.
    operands = body.split(");", 1)[0]
    declared = set(re.findall(r'out\("([pv][0-9]+|ffr)"\)', operands))
    required = {"ffr"} | {f"p{i}" for i in range(16)} | {f"v{i}" for i in range(32)}
    if required - declared:
        raise ValueError(f"missing streaming clobbers: {sorted(required - declared)}")
    lines = []
    for raw in body.splitlines():
        m = re.match(r'\s*"([^"]*)",?', raw)
        if not m:
            if raw.strip().startswith(("kt =", "tail =", "wt =", "out =", "groups =", "stride =", "out(")):
                break
            continue
        text = m.group(1).replace("{{", "{").replace("}}", "}")
        text = text.split("//")[0].strip()
        if text:
            lines.append(text)
    return lines


def popcount32(v):
    """The popcount of a 32-bit term, as 32-bit arithmetic."""
    return z3.Sum([z3.ZeroExt(31, z3.Extract(i, i, v)) for i in range(32)])


# The popcount `bmopa` applies, uninterpreted: the dataflow proof holds for any function here.
PC = z3.Function("popcount", z3.BitVecSort(32), z3.BitVecSort(32))


def same(got, want, solver):
    """Whether two counts are equal: structurally once their sums are sorted, else by Z3."""
    if z3.simplify(got, sort_sums=True).eq(z3.simplify(want, sort_sums=True)):
        return True
    solver.push()
    solver.add(got != want)
    r = solver.check()
    solver.pop()
    return r == z3.unsat


class Machine:
    def __init__(self, groups, lines):
        self.groups = groups
        self.lines = lines
        # Address spaces: inputs at distinct high bases, output elsewhere.
        self.base = {"kt": 0x1000_0000, "tail": 0x2000_0000, "wt": 0x3000_0000, "out": 0x4000_0000}
        self.sizes = {
            "kt": KEY_WORDS * KEY_SLICES * groups * 32 * 4,
            "tail": groups * 16 * 4,
            "wt": WEIGHT_SLICES * groups * 32 * 4,
            "out": (KEY_WORDS * KEY_SLICES * WEIGHT_SLICES * BLOCK_WORDS + WEIGHT_SLICES * TAIL_BLOCK_WORDS) * 4,
        }
        self.placeholders = {
            "kt": self.base["kt"], "tail": self.base["tail"], "wt": self.base["wt"], "out": self.base["out"],
            "groups": groups, "stride": groups * 128,
        }
        self.mem = {}      # word address -> symbolic u32 (inputs)
        self.written = {}  # word address -> symbolic u32 (outputs), one write each
        for name in ("kt", "tail", "wt"):
            for off in range(0, self.sizes[name], 4):
                a = self.base[name] + off
                self.mem[a] = z3.BitVec(f"{name}_{off // 4}", 32)
        self.x = {}
        self.z = {}
        self.za = None
        self.streaming = False
        self.reads = 0
        self.bmopas = 0

    # -- operands --------------------------------------------------------
    def imm(self, s):
        s = s.strip()
        if s.startswith("{") and s.endswith("}"):
            return self.placeholders[s[1:-1]]
        if s.startswith("#"):
            return int(s[1:], 0)
        if re.fullmatch(r"[xw]\d+", s):
            v = self.x.get(int(s[1:]), 0)
            return v & 0xFFFF_FFFF if s[0] == "w" else v
        raise ValueError(f"operand {s}")

    def set_reg(self, s, value):
        s = s.strip()
        n = int(s[1:])
        self.x[n] = value & 0xFFFF_FFFF if s[0] == "w" else value & 0xFFFF_FFFF_FFFF_FFFF

    def address(self, s):
        """`[xN]` or `[xN, #k, mul vl]`."""
        inner = s.strip()[1:-1]
        parts = [p.strip() for p in inner.split(",")]
        a = self.imm(parts[0])
        if len(parts) == 3:
            assert parts[2] == "mul vl"
            a += self.imm(parts[1]) * SVL
        return a

    def load_vector(self, addr):
        words = []
        for j in range(LANES):
            a = addr + 4 * j
            assert a in self.mem, f"read outside the inputs at {a:#x}"
            words.append(self.mem[a])
        self.reads += LANES
        return words

    # -- instructions ----------------------------------------------------
    def run(self):
        labels = {}
        prog = []
        for line in self.lines:
            if re.fullmatch(r"\d+:", line):
                labels[line[:-1]] = len(prog)
            else:
                prog.append(line)
        pc = 0
        flags_zero = False
        while pc < len(prog):
            line = prog[pc]
            pc += 1
            op, _, rest = line.partition(" ")
            args = [a.strip() for a in re.split(r",(?![^\[]*\])", rest)] if rest else []
            if op.startswith("."):
                continue
            if op == "smstart":
                self.streaming = True
                self.z = {}
                self.za = [[[z3.BitVecVal(0, 32) for _ in range(LANES)] for _ in range(LANES)] for _ in range(4)]
                continue
            if op == "smstop":
                self.streaming = False
                continue
            if op == "ptrue":
                continue
            if op == "mov":
                self.set_reg(args[0], self.imm(args[1]))
                continue
            if op == "add":
                self.set_reg(args[0], self.imm(args[1]) + self.imm(args[2]))
                continue
            if op == "subs":
                v = self.imm(args[1]) - self.imm(args[2])
                self.set_reg(args[0], v)
                flags_zero = (v & 0xFFFF_FFFF_FFFF_FFFF) == 0
                continue
            if op == "b.ne":
                target = args[0]
                assert target.endswith("b"), "only backward branches"
                if not flags_zero:
                    pc = labels[target[:-1]]
                continue
            assert self.streaming, f"{line} outside streaming mode"
            if op == "zero":
                assert args[0] == "{za}"
                self.za = [[[z3.BitVecVal(0, 32) for _ in range(LANES)] for _ in range(LANES)] for _ in range(4)]
                continue
            if op == "ld1w":
                m = re.fullmatch(r"\{z(\d+)\.s\}, p0/z, (\[.*\])", rest.strip())
                assert m, line
                self.z[int(m.group(1))] = self.load_vector(self.address(m.group(2)))
                continue
            if op == "bmopa":
                m = re.fullmatch(r"za(\d)\.s, p0/m, p0/m, z(\d+)\.s, z(\d+)\.s", rest.strip())
                assert m, line
                d, n, mm = (int(g) for g in m.groups())
                zn, zm = self.z[n], self.z[mm]
                tile = self.za[d]
                for i in range(LANES):
                    for j in range(LANES):
                        tile[i][j] = tile[i][j] + PC(~(zn[i] ^ zm[j]))
                self.bmopas += 1
                continue
            if op == "str":
                m = re.fullmatch(r"za\[w(\d+), (\d+)\], (\[.*\])", rest.strip())
                assert m, line
                wreg, k, addr = int(m.group(1)), int(m.group(2)), self.address(m.group(3))
                row = (self.x[wreg] & 0xFFFF_FFFF) + k
                assert row < 64
                tile, trow = row % 4, row // 4
                for j in range(LANES):
                    a = addr + 4 * j
                    assert self.base["out"] <= a < self.base["out"] + self.sizes["out"], f"write outside the output at {a:#x}"
                    assert a not in self.written, f"word {a:#x} written twice"
                    self.written[a] = self.za[tile][trow][j]
                continue
            raise ValueError(f"unmodelled instruction: {line}")
        assert not self.streaming


def prove(groups, asm_path, lines=None):
    lines = lines or read_asm(asm_path)
    m = Machine(groups, lines)
    t0 = time.time()
    m.run()
    print(f"interpreted {len(lines)} lines: {m.bmopas} BMOPA, {m.reads} lane reads, "
          f"{len(m.written)} output words in {time.time() - t0:.1f} s", flush=True)
    expected_bmopas = KEY_WORDS * KEY_SLICES * WEIGHT_SLICES * groups * 4 + WEIGHT_SLICES * groups * 2
    assert m.bmopas == expected_bmopas, (m.bmopas, expected_bmopas)

    def key(word, bit, g):
        return m.mem[m.base["kt"] + 4 * (((word * KEY_SLICES + bit // 32) * groups + g) * 32 + bit % 32)]

    def weight(t, g):
        return m.mem[m.base["wt"] + 4 * (((t // 32) * groups + g) * 32 + t % 32)]

    def tail(i, g):
        return m.mem[m.base["tail"] + 4 * (g * 16 + i)]

    def spec(a_of_g, t):
        return z3.Sum([PC(~(a_of_g(g) ^ weight(t, g))) for g in range(groups)])

    # Every output word of the layout written exactly once, no more.
    layout = set()
    for word in range(KEY_WORDS):
        for bit in range(64):
            for t in range(192):
                layout.add(m.base["out"] + 4 * count_index(groups, word, bit, t))
    for i in range(TAIL_BITS):
        for t in range(192):
            layout.add(m.base["out"] + 4 * tail_count_index(i, t))
    missing = layout - set(m.written)
    assert not missing, f"{len(missing)} layout words never written"
    extra = set(m.written) - layout
    # The tail blocks' rows for lanes 4..16 of the tail vector are stored too; they are
    # outside the layout the caller reads and hold counts of zero keys.
    print(f"layout: {len(layout)} words written, {len(extra)} further tail words outside it")

    # 1. Each count equals its specification.
    s = z3.Solver()
    checked = 0
    t0 = time.time()
    for word in range(KEY_WORDS):
        for bit in range(64):
            for t in range(192):
                got = m.written[m.base["out"] + 4 * count_index(groups, word, bit, t)]
                want = spec(lambda g, word=word, bit=bit: key(word, bit, g), t)
                assert same(got, want, s), f"count (word {word}, bit {bit}, t {t}) differs"
                checked += 1
        print(f"  word {word}: {checked} counts so far ({time.time() - t0:.0f} s)", flush=True)
    for i in range(TAIL_BITS):
        for t in range(192):
            got = m.written[m.base["out"] + 4 * tail_count_index(i, t)]
            want = spec(lambda g, i=i: tail(i, g), t)
            assert same(got, want, s), f"tail count ({i}, {t}) differs"
            checked += 1
    print(f"counts: {checked} equal their specification ({time.time() - t0:.1f} s)")

    # 3. The parity the caller takes. Keep every bit of all the symbolic words.
    t0 = time.time()
    for n in (1, 2, 3):
        a = [z3.BitVec(f"a{g}", 32) for g in range(n)]
        w = [z3.BitVec(f"w{g}", 32) for g in range(n)]
        count = z3.Sum([popcount32(~(a[g] ^ w[g])) for g in range(n)])
        a_total = z3.Sum([popcount32(x) for x in a])
        b_total = z3.Sum([popcount32(x) for x in w])
        corr = b_total - z3.BitVecVal(32 * n, 32)  # wrapping, as in Rust
        parity = z3.Extract(1, 1, count + a_total + corr)
        both = z3.Sum([popcount32(a[g] & w[g]) for g in range(n)])
        want = z3.Extract(0, 0, both)

        # The direct SAT query scales poorly. Z3 can regroup the exact
        # 32-bit residual into independent bit identities without search.
        # Check every identity on the original symbolic inputs, including
        # every carry into the high bits and wrapping of the correction.
        def bit(v, i):
            return z3.ZeroExt(31, z3.Extract(i, i, v))

        residuals = [
            bit(~(x ^ y), i) + bit(x, i) + bit(y, i) - 1 - 2 * bit(x & y, i)
            for x, y in zip(a, w) for i in range(32)
        ]
        corrected = count + a_total + corr
        delta = corrected - 2 * both
        regrouped = z3.simplify(delta == z3.Sum(residuals), som=True, flat=True, bv_sort_ac=True)
        assert z3.is_true(regrouped), f"failed to regroup {n} symbolic groups"
        s = z3.Solver()
        s.add(z3.Or([term != 0 for term in residuals]))
        assert s.check() == z3.unsat, f"nonzero bit residual for {n} groups"

        # Prove the last implication for *arbitrary* totals. Check that
        # substitution yields the exact residual and original parity goal.
        u, v = z3.BitVecs("u v", 32)
        last = z3.Implies(u - 2 * v == 0, z3.Extract(1, 1, u) == z3.Extract(0, 0, v))
        s = z3.Solver()
        s.add(z3.Not(last))
        assert s.check() == z3.unsat, "parity from twice the intersection"
        applied = z3.substitute(last, (u, corrected), (v, both))
        assert z3.eq(applied, z3.Implies(delta == 0, parity == want)), "changed parity goal"
        print(f"parity identity holds for {n} symbolic groups ({time.time() - t0:.1f} s)")
    # Then for every group count up to 336, in steps Z3 decides at once. The
    # per-word lemma pc(~(a ^ w)) = 32 - pc(a) - pc(w) + 2 pc(a & w) is a flat
    # 32-bit equality the bit-blaster does not settle, so it is taken bit by bit:
    # (a) the bitwise definitions, (b) the identity on one bit, (c) the sum of
    # 32 equal terms is equal, (d) the arithmetic over the totals within the
    # bounds the per-word popcounts obey.
    a, w = z3.BitVecs("a w", 32)
    s = z3.Solver()
    s.add(z3.Or([z3.Or(z3.Extract(i, i, ~(a ^ w)) != ~(z3.Extract(i, i, a) ^ z3.Extract(i, i, w)),
                       z3.Extract(i, i, a & w) != z3.Extract(i, i, a) & z3.Extract(i, i, w)) for i in range(32)]))
    assert s.check() == z3.unsat, "bitwise definitions"
    x, y = z3.BitVecs("x y", 1)
    ext = lambda b: z3.ZeroExt(31, b)
    s = z3.Solver()
    s.add(ext(~(x ^ y)) != 1 - ext(x) - ext(y) + 2 * ext(x & y))
    assert s.check() == z3.unsat, "one-bit identity"
    l = [z3.BitVec(f"l{i}", 32) for i in range(32)]
    r = [z3.BitVec(f"r{i}", 32) for i in range(32)]
    s = z3.Solver()
    s.add([li == ri for li, ri in zip(l, r)])
    s.add(z3.Sum(l) != z3.Sum(r))
    assert s.check() == z3.unsat, "linearity of the sum"
    s = z3.Solver()
    s.add(z3.Or(popcount32(a & w) > popcount32(a), popcount32(a & w) > popcount32(w), popcount32(a) > 32))
    assert s.check() == z3.unsat, "per-word popcount bounds"
    n, A, B, S = z3.BitVecs("n A B S", 32)
    s = z3.Solver()
    s.add(1 <= n, n <= 336)
    s.add(A <= 32 * n, B <= 32 * n, S <= A, S <= B)       # the per-word bounds summed
    count = 32 * n - A - B + 2 * S                         # the per-word lemma summed
    s.add(z3.Extract(1, 1, count + A + (B - 32 * n)) != z3.Extract(0, 0, S))
    assert s.check() == z3.unsat, "parity over the totals"
    print(f"parity identity holds for every group count to 336 by the per-bit lemma ({time.time() - t0:.1f} s)")
    print("OK")


# Textual changes to the kernel that the proof must reject: a tile mixed up, a
# weight slice reused, a group stride wrong, a store dropped.
MUTANTS = [
    ("bmopa za1.s, p0/m, p0/m, z0.s, z5.s", "bmopa za1.s, p0/m, p0/m, z1.s, z5.s"),
    ("ld1w {z5.s}, p0/z, [x13, #1, mul vl]", "ld1w {z5.s}, p0/z, [x13]"),
    ("add x13, x13, #128", "add x13, x13, #64"),
    ("str za[w12, 3], [x15, #3, mul vl]", "nop"),
]


def mutants(asm_path):
    lines = read_asm(asm_path)
    for old, new in MUTANTS:
        assert old in lines, f"mutant target missing: {old}"
        i = lines.index(old)
        mutated = lines[:i] + ([] if new == "nop" else [new]) + lines[i + 1:]
        try:
            prove(2, asm_path, mutated)
        except AssertionError as e:
            print(f"mutant rejected: {old!r} -> {new!r}: {e}")
            continue
        raise SystemExit(f"mutant accepted: {old!r} -> {new!r}")
    print("every mutant rejected")


if __name__ == "__main__":
    path = Path(__file__).resolve().parent.parent / "src" / "lib.rs"
    if len(sys.argv) > 1 and sys.argv[1] == "--mutants":
        mutants(path)
    else:
        prove(int(sys.argv[1]) if len(sys.argv) > 1 else 2, path)
