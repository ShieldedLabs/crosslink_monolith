"""Supply the commission split as a witness. TLC checks it, the payouts and the observed post-state."""

from dataclasses import replace


def digits(value, length):
    if not 0 <= value < 10000**length:
        raise ValueError("unrepresentable amount")
    return [value // 10000**i % 10000 for i in range(length)]


def wide(value):
    if not 0 <= value < 2**64:
        raise ValueError("amount outside u64")
    return digits(value, 5)


def unwide(limbs):
    return sum(limb * 10000**i for i, limb in enumerate(limbs))


def arithmetic():
    """Exercise carries and products against independent unbounded arithmetic."""
    values = [0, 1, 10, 9999, 10000, 10001, 10**8 - 1, 2**31, 10**16 - 1, 2**64 - 1]
    return [dict(a=wide(a), b=wide(b), less=a < b, sum=digits(a + b, 5), product=digits(a * b, 10))
            for a in values for b in values]


def reward_row(b, rules):
    before, after = b.after, b.paid
    if (list(before.bonds) != list(after.bonds) or list(before.banks) != list(after.banks)
            or any(replace(after.bonds[k], value=v.value) != v for k, v in before.bonds.items())):
        raise ValueError(f"{b.hash}: rewards changed keys, ordering or bond metadata")
    # The five-limb representation has room for every u64 amount and
    # its successor. Also bound the sums of values the payout bounds add.
    wide(sum(x.value for x in before.bonds.values()) + sum(before.banks.values()))
    r = dict(subsidy=wide(b.subsidy), deductions=wide(b.deductions), issued=wide(b.issue),
             miner=wide(b.miner), live=b.height >= rules.issuance)
    bonds = [dict(active=v.status == "A", old=v.value, new=after.bonds[k].value)
             for k, v in before.bonds.items()]
    banks = [dict(old=v, new=after.banks[k]) for k, v in before.banks.items()]
    def encode(values):
        return {k: list(map(wide, v)) if isinstance(v, list) else wide(v) for k, v in values.items()}

    r.update(cap=rules.cap, bonds=[dict(x, old=wide(x["old"]), new=wide(x["new"])) for x in bonds],
             banks=list(map(encode, banks)), before=list(map(wide, before.pools)),
             after=list(map(wide, after.pools)))
    commission = b.issue // 10
    r.update(bondPool=wide(b.issue - commission), finalizerPool=wide(commission))
    return r
