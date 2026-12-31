"""A fork in each tree. A sibling can have the same height and even the same snapshot."""

import unittest
from contextlib import redirect_stdout
from io import StringIO

from ancestry import ancestry_rows, contract, decided_prefix
from replay import replay

G0, A0, B0, X0, H0, J0, K0, L0, M0, N0 = (f"{i:064x}" for i in range(10))
BASE = f"""Ancestry 1
Gate {A0} {G0} - - Accept
Commit {A0} {G0} -
Gate {B0} {G0} - - Accept
Commit {B0} {G0} -
Gate {X0} {B0} - - Accept
Commit {X0} {B0} -
Check {H0} - {G0} Accept
Decide {H0} - {G0}
Check {J0} {H0} {G0} Accept
Decide {J0} {H0} {G0}
Check {K0} {J0} {A0} Accept
Decide {K0} {J0} {A0}
"""


# Contract fixtures specify the harness instructions independently of the
# recorded rows. G branches to A-B-C and D-E; H-J-K-L is the decided TFC path.
G, A, B, C, D, E, F, I, O, P, Q, Z, H, J, K, R, T, U, M, L, S = (
    f"{i + 20:064x}" for i in range(21)
)
CONTRACT_TRACE = f"""Ancestry 1
Gate {A} {G} - - Accept
Commit {A} {G} -
Gate {B} {A} - - Accept
Commit {B} {A} -
Gate {C} {B} - - Accept
Commit {C} {B} -
Gate {D} {G} - - Accept
Commit {D} {G} -
Gate {E} {D} - - Accept
Commit {E} {D} -
Check {H} - {G} Accept
Decide {H} - {G}
Check {J} {H} {G} Accept
Decide {J} {H} {G}
Check {K} {J} {A} Accept
Decide {K} {J} {A}
Check {R} {K} {A} Reject
Check {T} {K} {G} Reject
Check {U} {K} {E} Reject
Check {M} {K} {C} Accept
Check {L} {K} {B} Accept
Decide {L} {K} {B}
Gate {F} {E} - {J} Accept
Commit {F} {E} {J}
Gate {I} {F} {J} {L} Accept
Commit {I} {F} {L}
Gate {O} {I} {L} {L} Accept
Commit {O} {I} {L}
"""
NEGATIVE_GATES = f"Gate {P} {O} {L} {K} Reject\nGate {Q} {O} {L} - Reject\nGate {Z} {O} {L} {M} Defer\n"
INSTRUCTION_LOG = "\n".join([
    f"  P  LOAD_POW (1 - {A}, parent: {G})",
    f"  P  LOAD_POW (2 - {B}, parent: {A})",
    f"  P  LOAD_POW (3 - {C}, parent: {B})",
    f"  P  LOAD_POW (1 - {D}, parent: {G})",
    f"  P  LOAD_POW (2 - {E}, parent: {D})",
    f"  P  LOAD_POS ({H}, snapshot: {G}, hdrs: [a .. b])",
    f"  P  LOAD_POS ({J}, snapshot: {G}, hdrs: [a .. b])",
    f"  P  LOAD_POS ({K}, snapshot: {A}, hdrs: [a .. b])",
    f"  P  CHECK_POS ({R}) [ SHOULD_FAIL ]",
    f"  P  CHECK_POS ({T}) [ SHOULD_FAIL ]",
    f"  P  CHECK_POS ({U}) [ SHOULD_FAIL ]",
    f"  P  CHECK_POS ({M})",
    f"  P  LOAD_POS ({L}, snapshot: {B}, hdrs: [a .. b])",
    f"  P  LOAD_POW (3 - {F}, parent: {E})",
    f"  P  LOAD_POW (4 - {I}, parent: {F})",
    f"  P  LOAD_POW (5 - {O}, parent: {I})",
    f"  P  LOAD_POW (6 - {P}, parent: {O}) [ SHOULD_FAIL ]",
    f"  P  LOAD_POW (6 - {Q}, parent: {O}) [ SHOULD_FAIL ]",
    f"  P  LOAD_POW (6 - {Z}, parent: {O}) [ SHOULD_DEFER ]",
    "Test done, shutting down",
]) + "\n"
# A node that refuses before the gate also refuses S, which cites the unknown
# sibling M, and holds Z, which cites an undecided TFC, pending.
PRE_GATE_LOG = INSTRUCTION_LOG.replace(
    f"  P  LOAD_POW (6 - {Z}, parent: {O}) [ SHOULD_DEFER ]",
    f"  P  LOAD_POW (6 - {S}, parent: {O}) [ SHOULD_FAIL ]\n"
    f"  P  LOAD_POW (6 - {Z}, parent: {O}) [ SHOULD_DEFER ]")
EARLY_REJECTIONS = "\n".join(
    f"ts=2026-12-24T03:00:00Z level=WARN event=block.rejected "
    f"target=zebra_state::new_network height=6 hash={child} phase=commitment "
    "reason=InvalidBlockCommitment(InvalidPointerHistory)"
    for child in (P, Q, S)
) + "\n"


class ContractTests(unittest.TestCase):
    def test_retained_certificate_identities(self):
        target = [
            dict(hash=block, height=i, predecessor=parent, root=G)
            for i, (block, parent) in enumerate(zip((H, J, K, L), ("-", H, J, K), strict=True))
        ]
        submitted = [(row["hash"], dict(index=i, audit_input=row)) for i, row in enumerate(target)]
        good = dict(index=4, audit_input=dict(decided=target))
        self.assertEqual(decided_prefix(submitted, good), target)
        for read in (
            dict(good, audit_input=None),
            dict(good, index=3),
            dict(good, audit_input=dict(decided=target[:-1])),
            dict(good, audit_input=dict(decided=target[:2] + target[2:][::-1])),
            dict(good, audit_input=dict(decided=target[:-1] + [dict(target[-1], hash=M)])),
            dict(good, audit_input=dict(decided=target[:-1] + [dict(target[-1], root=M)])),
        ):
            with self.subTest(read=read), self.assertRaises(ValueError):
                decided_prefix(submitted, read)

    def check(self, trace, log):
        with redirect_stdout(StringIO()) as output:
            contract(trace, log)
        return output.getvalue()

    def test_gate_verdicts(self):
        self.assertIn("Matched 11 PoW gates", self.check(
            CONTRACT_TRACE + NEGATIVE_GATES, INSTRUCTION_LOG))

    def test_pre_gate_commitment_verdicts(self):
        self.assertIn("three pre-gate commitment rejections", self.check(
            CONTRACT_TRACE, EARLY_REJECTIONS + PRE_GATE_LOG))

    def test_missing_pre_gate_evidence(self):
        log = EARLY_REJECTIONS + PRE_GATE_LOG
        sibling_rejection = EARLY_REJECTIONS.splitlines()[2] + "\n"
        for index, mutated in enumerate((
            log.replace(EARLY_REJECTIONS.splitlines()[0] + "\n", ""),
            # The sibling citation held pending, or never submitted, is not this suffix.
            log.replace(sibling_rejection, ""),
            log.replace(sibling_rejection, "").replace(
                f"{S}, parent: {O}) [ SHOULD_FAIL ]", f"{S}, parent: {O}) [ SHOULD_DEFER ]"),
            log.replace(sibling_rejection, "").replace(
                f"  P  LOAD_POW (6 - {S}, parent: {O}) [ SHOULD_FAIL ]\n", ""),
            EARLY_REJECTIONS.replace(sibling_rejection, "") + INSTRUCTION_LOG,
            log.replace(f"hash={S}", f"hash={Q}"),
            log.replace(f"LOAD_POW (6 - {S}, parent: {O})", f"LOAD_POW (6 - {S}, parent: {I})"),
            log.replace(f"height=6 hash={S}", f"height=7 hash={S}").replace(
                f"LOAD_POW (6 - {S}", f"LOAD_POW (7 - {S}"),
            log.replace(S, Z),
            log.replace(f"hash={P}", f"hash={Z}"),
            log.replace(f"height=6 hash={P}", f"height=7 hash={P}"),
            log.replace(f"hash={P}", f"hash={Q}"),
            log.replace(Z, Q),
            log.replace(Z, A),
            log.replace(f"height=6 hash={Q}", f"height=7 hash={Q}").replace(
                f"LOAD_POW (6 - {Q}", f"LOAD_POW (7 - {Q}"),
            log.replace("phase=commitment", "phase=crosslink"),
            log.replace("Test done, shutting down", ""),
            log.replace(f"LOAD_POW (6 - {Z}", f"LOAD_POW (7 - {Z}"),
            log.replace(f"P  LOAD_POW (6 - {Z}", f"F  LOAD_POW (6 - {Z}"),
            log.replace(f"{Z}, parent: {O}) [ SHOULD_DEFER ]",
                        f"{Z}, parent: {O}) [ SHOULD_FAIL ]"),
        )):
            with self.subTest(index=index), self.assertRaises(ValueError):
                self.check(CONTRACT_TRACE, mutated)

    def test_unmatched_verdicts_and_publications(self):
        for mutated in (
            CONTRACT_TRACE.replace(f"Commit {I} {F} {L}\n", ""),
            CONTRACT_TRACE.replace(f"Commit {I} {F} {L}", f"Commit {I} {F} {K}"),
            CONTRACT_TRACE.replace(f"Commit {I} {F} {L}", f"Commit {I} {B} {L}"),
            CONTRACT_TRACE.replace(f"Decide {L} {K} {B}", f"Decide {L} {K} {G}"),
            CONTRACT_TRACE.replace(f"Decide {L} {K} {B}", f"Decide {L} {J} {B}"),
            CONTRACT_TRACE.replace(f"Check {U} {K} {E} Reject",
                                   f"Check {U} {K} {E} Accept"),
            CONTRACT_TRACE + f"Gate {Z} {O} {L} {M} Defer\n",
        ):
            with self.subTest(mutated=mutated), self.assertRaises(ValueError):
                self.check(mutated, EARLY_REJECTIONS + PRE_GATE_LOG)
        with self.assertRaises(ValueError):
            self.check(CONTRACT_TRACE + NEGATIVE_GATES.replace(
                f"Gate {P} {O} {L} {K} Reject", f"Gate {P} {O} {L} - Reject"), INSTRUCTION_LOG)
        with self.assertRaises(ValueError):
            self.check(CONTRACT_TRACE, (EARLY_REJECTIONS + PRE_GATE_LOG).replace(
                f"{P}, parent: {O})", f"{P}, parent: {D})"))


class AncestryTests(unittest.TestCase):
    def check(self, text, rule, valid):
        result = replay(text, rule)
        self.assertEqual(result.returncode, 0 if valid else 12, result.stdout)
        if not valid:
            self.assertIn(f"Invariant Observed{rule} is violated", result.stdout)

    def test_c1(self):
        # Supply both paths to replay, even though the current node stores just one.
        fork = BASE + f"""Check {L0} {J0} {A0} Accept
Decide {L0} {J0} {A0}
Gate {M0} {A0} - {K0} Accept
Commit {M0} {A0} {K0}
"""
        for target in (K0, L0, J0, "-", X0):
            with self.subTest(target=target):
                self.check(fork + f"Gate {N0} {M0} {K0} {target} Accept\n", "C1", target == K0)

    def test_c4(self):
        self.check(BASE, "C4", True)
        for snap in (A0, G0, X0):
            with self.subTest(snapshot=snap):
                self.check(BASE + f"Check {L0} {K0} {snap} Accept\n", "C4", False)

    def test_incomplete(self):
        for text in (BASE[:-1], BASE.replace(f"Check {K0}", f"Check {L0}"),
                     BASE.replace("Accept", "Defer"), BASE.replace("Accept", "Typo"),
                     BASE.replace(f"Commit {X0} {B0}", f"Commit {X0} {A0}")):
            with self.subTest(text=text), self.assertRaises(ValueError):
                ancestry_rows(text, "C4")
