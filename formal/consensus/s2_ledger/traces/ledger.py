"""Join contextual staking results to the writer's tree, including losing branches."""

from dataclasses import dataclass, field, replace
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[2] / "fork_choice/traces"))
from participation import HASH, boolean, history

KINDS = {"Create", "Redelegate", "Unbond", "Withdraw", "ConvertFinalizerReward", "PublishHotKey"}


def number(value, bits=32):
    if not re.fullmatch(r"0|[1-9][0-9]*", value) or int(value) >= 2**bits:
        raise ValueError(f"bad u{bits}: {value}")
    return int(value)


def identity(value):
    if not re.fullmatch(HASH, value):
        raise ValueError(f"bad identity: {value}")
    return value


def items(token):
    return [] if token == "-" else [item.split(":") for item in token.split(",")]


@dataclass(frozen=True)
class Rules:
    period: int
    window: int
    delay: int
    cap: int
    staking: int
    issuance: int
    burns: tuple

    @classmethod
    def parse(cls, fields):
        *numbers, burns = fields
        if len(numbers) != 6:
            raise ValueError("wrong number of staking parameters")
        rules = cls(*map(number, numbers),
                    tuple((number(h, 64), identity(key)) for h, key in items(burns)))
        if not (0 < rules.window <= rules.period and rules.window < rules.delay and rules.cap
                and rules.staking <= rules.issuance):
            raise ValueError("invalid staking parameters")
        return rules


@dataclass(frozen=True)
class Bond:
    value: int
    target: str
    created: int
    index: int
    tx: str
    status: str


@dataclass
class Balance:
    bonds: dict
    banks: dict
    pools: tuple

    @classmethod
    def parse(cls, fields):
        entries, amounts, pools = fields
        bonds, banks = {}, {}
        for key, value, target, created, index, tx, status in items(entries):
            if key in bonds or not re.fullmatch(r"A|U[1-9][0-9]*", status):
                raise ValueError("duplicate bond or invalid bond state")
            bonds[identity(key)] = Bond(number(value, 64), identity(target), number(created),
                                        number(index), identity(tx), status)
        for key, value in items(amounts):
            if key in banks:
                raise ValueError("repeated bank")
            banks[identity(key)] = number(value, 64)
        if any(b.target not in banks for b in bonds.values()) or len(pools.split(":")) != 3:
            raise ValueError("missing bank or pool")
        return cls(bonds, banks, tuple(number(v, 64) for v in pools.split(":")))


@dataclass(frozen=True)
class Action:
    block: str
    parent: str
    height: int
    index: int
    tx: str
    kind: str
    key: str
    source: str
    target: str
    amount: int
    spends: str
    candidate: str
    accepted: bool
    conversion: tuple | None = None

    @classmethod
    def parse(cls, fields):
        block, parent, height, index, tx, kind, key, source, target, amount, spends, result, ok = fields
        if kind not in KINDS or (source != "-") != (kind == "Redelegate"):
            raise ValueError("unexpected staking action or source")
        if kind == "PublishHotKey" and (amount != "0" or spends != "-"):
            raise ValueError("hot-key publication must not transfer stake")
        if source != "-":
            identity(source)
        if spends != "-":
            identity(spends)
        if result not in ("unread", "-"):
            number(result)
        return cls(identity(block), identity(parent), number(height), number(index), identity(tx),
                   kind, identity(key), source, identity(target), number(amount, 64),
                   spends, result, boolean(ok))


@dataclass
class Block:
    hash: str
    parent: str
    height: int
    pointer: str
    order: list
    before: Balance
    actions: list = field(default_factory=list)
    after: Balance | None = None
    paid: Balance | None = None
    subsidy: int = 0
    deductions: int = 0
    miner: int = 0
    issue: int = 0

    @classmethod
    def begin(cls, fields):
        block, parent, height, pointer, txs, *balances = fields
        if pointer != "-":
            identity(pointer)
        order = [(number(i), identity(tx)) for i, tx in items(txs)]
        indices = [i for i, _ in order]
        if 0 in indices or indices != sorted(set(indices)):
            raise ValueError("staking coinbase or invalid action order")
        return cls(identity(block), identity(parent), number(height), pointer, order, Balance.parse(balances))

    def observe(self, rows):
        for index, tx in self.order:
            tag, *fields = next(rows).split()
            authorization = None
            if tag == "Conversion":
                block, conversion_tx, names, expected, signed = fields
                if (identity(block), identity(conversion_tx)) != (self.hash, tx):
                    raise ValueError("conversion authorization identity mismatch")
                authorization = (identity(names), identity(expected), boolean(signed))
                tag, *fields = next(rows).split()
            if tag != "Action":
                raise ValueError("missing contextual check")
            a = replace(Action.parse(fields), conversion=authorization)
            if (a.kind == "ConvertFinalizerReward") != (authorization is not None):
                raise ValueError("missing or misplaced conversion authorization")
            if (a.block, a.parent, a.height, a.index, a.tx) != (self.hash, self.parent, self.height, index, tx):
                raise ValueError("action does not match the submitted block")
            self.actions.append(a)
            if not a.accepted:
                return
        # These captures stop on the first rejected action. Unsupported
        # speculative passes and later validation failures fail closed.
        def read(stage):
            tag, block, *fields = next(rows).split()
            if tag != stage or block != self.hash:
                raise ValueError(f"expected {stage} for {self.hash}")
            return fields

        subsidy, deductions, miner, *balances = read("Actions")
        self.after = Balance.parse(balances)
        self.subsidy, self.deductions, self.miner = (number(x, 64) for x in (subsidy, deductions, miner))
        issue, = read("Issue")
        self.issue = number(issue, 64)
        self.paid = Balance.parse(read("Rewards"))


class Ledger:
    """One capture, starting at genesis. A successful action alone does not prove commit."""

    def __init__(self, staking, finality):
        events = history(finality, require_decision=False)
        root, = events[0]["best"]
        self.sigma = events[0]["sigma"]
        self.paths = {root: [root]}
        self.cited = {root: "-"}
        self.commits = {}
        for event in events:
            if event["commit"]:
                child, parent, cited, _ = event["args"]
                self.paths[child] = self.paths[parent] + [child]
                self.cited[child] = cited
                self.commits[child] = event

        if not staking.startswith("Staking 2\n") or not staking.endswith("\n"):
            raise ValueError("invalid or truncated staking trace")
        self.blocks = {}
        rows = iter(staking.splitlines()[1:])
        try:
            tag, *fields = next(rows).split()
            if tag != "Rules":
                raise ValueError("missing staking parameters")
            self.rules = Rules.parse(fields)
            admitted = []
            for line in rows:
                tag, *fields = line.split()
                if tag != "Begin":
                    raise ValueError(f"unexpected staking row: {tag}")
                b = Block.begin(fields)
                if (b.hash in self.blocks or b.hash == root or b.parent not in self.paths
                        or (b.parent != root and b.parent not in self.blocks)
                        or len(self.paths[b.parent]) != b.height):
                    raise ValueError("unknown parent, repeated block or wrong height")
                b.observe(rows)
                if b.paid is not None:
                    if (self.paths.get(b.hash, [])[-2:] != [b.parent, b.hash]
                            or (b.pointer == "-") != (self.cited[b.hash] == "-")):
                        raise ValueError("writer and staking check disagree on ancestry or citation")
                    admitted.append(b.hash)
                self.blocks[b.hash] = b
        except StopIteration as exc:
            raise ValueError("incomplete staking trace") from exc
        if not self.blocks or admitted != list(self.commits):
            raise ValueError("staking trace does not cover the writer's commits")

    def withdrawals(self):
        """Use the committed unbond on this branch, never one from a sibling."""
        rows = []
        for block in self.blocks.values():
            for a in block.actions:
                if a.kind != "Withdraw":
                    continue
                path = self.paths[a.parent]
                matches = [u for b in path[1:] for u in self.blocks[b].actions
                           if u.kind == "Unbond" and u.key == a.key and u.tx == a.spends]
                if len(matches) != 1 or a.accepted != (a.block in self.commits):
                    raise ValueError("unmatched unbond or withdrawal commit")
                rows.append(dict(parent=path, cited=self.cited[a.parent], sigma=self.sigma,
                                 unbonded=matches[0].height,
                                 read=a.candidate != "unread",
                                 candidate=[int(a.candidate)] if a.candidate.isdecimal() else [],
                                 accepted=a.accepted))
        return rows
