"""Supply quotient witnesses. TLC checks the products, payouts and observed post-state."""

from dataclasses import replace


def digits(value, length):
    if not 0 <= value < 10000**length:
        raise ValueError("unrepresentable amount")
    return [value // 10000**i % 10000 for i in range(length)]


def wide(value):
    if not 0 <= value < 2**64:
        raise ValueError("amount outside u64")
    return digits(value, 5)


def arithmetic():
    """Exercise carries and products against independent unbounded arithmetic."""
    values = [0, 1, 10, 9999, 10000, 10001, 10**8 - 1, 2**31, 10**16 - 1, 2**64 - 1]
    return [dict(a=wide(a), b=wide(b), less=a < b, sum=digits(a + b, 5), product=digits(a * b, 10))
            for a in values for b in values]


def allocate(pool, weights, high_key):
    total = sum(weights)
    base = [w * pool // total if total else 0 for w in weights]
    paid = base.copy()
    rest = pool - sum(base) if total else 0
    if rest:
        winner = max(range(len(weights)), key=lambda k: (weights[k], k if high_key else -k))
        paid[winner] += rest
    return dict(base=base, rest=rest, paid=paid)


def shares(bonds, banks, cap, issued):
    """Only the allocation witnesses come from Python. Rewards.tla checks them independently."""
    stakes = [f["old"] for f in banks]
    weights = []
    for b in bonds:
        value = b["old"] if b["active"] else 0
        weights.append(value)
        stakes[b["owner"] - 1] += value
    ranked = sorted(range(len(banks)), key=lambda i: (stakes[i], i), reverse=True)
    roster = set(ranked[:cap])
    weights.extend(f["old"] if i in roster else 0 for i, f in enumerate(banks))
    commission = issued // 10
    return dict(
        bondPool=issued - commission, finalizerPool=commission,
        distribution=allocate(issued - commission, weights, False),
        commission=allocate(commission, [x if i in roster else 0 for i, x in enumerate(stakes)], True),
    )


def reward_row(b, rules):
    before, after = b.after, b.paid
    if (list(before.bonds) != list(after.bonds) or list(before.banks) != list(after.banks)
            or any(replace(after.bonds[k], value=v.value) != v for k, v in before.bonds.items())):
        raise ValueError(f"{b.hash}: rewards changed keys, ordering or bond metadata")
    # The five-limb representation has room for every u64 amount and
    # its successor. Also bound all intermediate sums of position weights.
    wide(sum(x.value for x in before.bonds.values()) + sum(before.banks.values()))
    r = dict(subsidy=wide(b.subsidy), deductions=wide(b.deductions), issued=wide(b.issue),
             miner=wide(b.miner), live=b.height >= rules.issuance, split=b.height >= rules.split)
    owners = {key: i for i, key in enumerate(before.banks, 1)}
    bonds = [dict(active=v.status == "A", owner=owners[v.target], old=v.value, new=after.bonds[k].value)
             for k, v in before.bonds.items()]
    banks = [dict(old=v, new=after.banks[k]) for k, v in before.banks.items()]
    def encode(values):
        return {k: list(map(wide, v)) if isinstance(v, list) else wide(v) for k, v in values.items()}

    r.update(cap=rules.cap, bonds=[dict(x, old=wide(x["old"]), new=wide(x["new"])) for x in bonds],
             banks=list(map(encode, banks)), before=list(map(wide, before.pools)),
             after=list(map(wide, after.pools)))
    if r["split"]:
        amounts = shares(bonds, banks, rules.cap, b.issue)
        r.update(bondPool=wide(amounts["bondPool"]), finalizerPool=wide(amounts["finalizerPool"]),
                 distribution=encode(amounts["distribution"]), commission=encode(amounts["commission"]))
    return r
