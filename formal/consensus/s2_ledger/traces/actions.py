"""Replay ledger effects in block order. TLC decides admissibility independently."""

from dataclasses import replace

from .ledger import Balance, Bond


def nonzero(banks):
    return {k: v for k, v in banks.items() if v}


def matches(observed, bonds, banks, pools, made=(), deposits=0, conversions=None):
    """Bond records and pools exactly; values to the share pool's rounding.

    A mint rounds its shares down and leaves the fraction in the pool, so a bond made or
    converted in the block reads its amount or a zatoshi less, and every holder may gain under
    a zatoshi for each deposit made after it. A conversion can cost its bank a zatoshi more than its
    amount as read.
    """
    conversions = conversions or {}
    if observed.bonds.keys() != bonds.keys() or observed.pools != tuple(pools):
        return False
    for key, bond in bonds.items():
        seen = observed.bonds[key]
        if replace(seen, value=bond.value) != bond:
            return False
        own = 1 if key in made else 0
        if not bond.value - own <= seen.value <= bond.value + deposits - own:
            return False
    seen, expected = nonzero(observed.banks), nonzero(banks)
    for key in seen.keys() | expected.keys():
        value, bank = seen.get(key, 0), expected.get(key, 0)
        if not bank - conversions.get(key, 0) <= value <= bank + deposits:
            return False
    return True


def observation(ledger, b, a, bond, bank):
    p = ledger.rules
    path = ledger.paths[b.parent]
    state = {"A": "Active", "U": "Unbonding"}
    # TLC uses small integers. Only comparisons survive here. Do all value
    # transfers before this projection, with arbitrary-precision integers.
    value = bond.value if bond else 0
    rank = sorted({0, value, bank, a.amount}).index
    rules = dict(staking=min(p.staking, b.height + 1), period=p.period, window=p.window, delay=p.delay)
    return dict(
        rules=rules, height=b.height, bank=rank(bank),
        path=path if a.kind == "Withdraw" else [], cited=ledger.cited[b.parent], sigma=ledger.sigma,
        bond=dict(state=state[bond.status[0]] if bond else "Missing", value=rank(value),
                  tx=bond.tx if bond else "-", target=bond.target if bond else "-",
                  created=bond.created if bond else 0,
                  unbonded=int(bond.status[1:]) if bond and bond.status.startswith("U") else 0),
        action=dict(kind=a.kind, amount=rank(a.amount), source=a.source, spends=a.spends,
                    powerOfTen=a.amount in {10**i for i in range(20)},
                    conversionNames=a.conversion[0] if a.conversion else "-",
                    conversionExpected=a.conversion[1] if a.conversion else "-",
                    conversionSigned=a.conversion[2] if a.conversion else False),
        accepted=a.accepted,
    )


def apply(a, bonds, banks, pools):
    """Update the independent copy only after an observed successful check."""
    # Hot-key publication changes the key registry, not this staking ledger.
    # Its admission rule belongs to the hot-key model, not Staking.ValidAction.
    if a.kind == "PublishHotKey":
        return
    if a.kind in ("Create", "ConvertFinalizerReward"):
        bonds[a.key] = Bond(a.amount, a.target, a.height, a.index, a.tx, "A")
        pools[0] += a.amount
        if a.kind == "ConvertFinalizerReward":
            banks[a.target] -= a.amount
            pools[2] -= a.amount
        return
    bond = bonds[a.key]
    if a.kind == "Withdraw":
        pools[1] -= bond.value
        del bonds[a.key]
        return
    bond = replace(bond, tx=a.tx)
    if a.kind == "Redelegate":
        bond = replace(bond, target=a.target)
    elif a.kind == "Unbond":
        # The value pools move from delegated to undelegated when the block settles them from
        # the share pool, after its payout, not here.
        bond = replace(bond, status=f"U{a.height}")
    bonds[a.key] = bond


def burn_row(ledger, b, parent, targets):
    """A direct history of exposure, independent of Zebra's reverse calculation."""
    p = ledger.rules
    if not set(b.before.bonds) <= set(parent.bonds):
        raise ValueError("burn added bond records")
    bonds, banks = [], []
    ancestors = [ledger.blocks[h] for h in ledger.paths[b.parent][1:]]
    for key, bond in parent.bonds.items():
        after = b.before.bonds.get(key)
        if after not in (None, bond):
            raise ValueError("burn changed a bond it left")
        history = []
        for ancestor in ancestors:
            old = ancestor.paid.bonds.get(key)
            # The key can have named another bond before this one was created. Its redelegates
            # away expose the key, and its block-end targets do not.
            delegated = (old is not None and (old.created, old.index) == (bond.created, bond.index)
                         and old.status == "A" and old.target in targets)
            left = any(a.kind == "Redelegate" and a.key == key and a.source in targets
                       for a in ancestor.actions)
            if delegated or left:
                history.append(dict(height=ancestor.height, delegated=delegated, left=left))
        bonds.append(dict(history=history, before=bond.status, after=after.status if after else "-"))
    for key in sorted(parent.banks.keys() | b.before.banks.keys() | targets):
        x, y = parent.banks.get(key, 0), b.before.banks.get(key, 0)
        rank = sorted({0, x, y}).index
        banks.append(dict(targeted=key in targets, before=rank(x), after=rank(y)))
    rank = sorted(set(parent.pools + b.before.pools)).index
    return dict(height=b.height, calendar=dict(period=p.period, window=p.window),
                bonds=bonds, banks=banks, before=list(map(rank, parent.pools)),
                after=list(map(rank, b.before.pools)))


def after_burn_pools(parent, b, targets):
    """Check what the burn removed. The pools settle from the share pool after the payout, so
    the paid pools already leave out the burned value, which the NSM gains."""
    if b.paid is None or b.before.pools != parent.pools or not set(b.before.bonds) <= set(parent.bonds):
        raise ValueError(f"{b.hash}: incomplete or changed pre-burn ledger")
    burned = [0, 0, 0]
    for key, bond in parent.bonds.items():
        after = b.before.bonds.get(key)
        if after not in (None, bond):
            raise ValueError(f"{b.hash}: burn changed a bond it left")
        if after is None:
            burned[0 if bond.status == "A" else 1] += bond.value
    for key in parent.banks.keys() | b.before.banks.keys():
        old, new = parent.banks.get(key, 0), b.before.banks.get(key, 0)
        if key in targets:
            # A finalizer the burn leaves with nothing drops out of the share pool, so an
            # unlisted bank is an empty one.
            if new:
                raise ValueError(f"{b.hash}: unburned reward bank")
            burned[2] += old
        elif old != new:
            raise ValueError(f"{b.hash}: burn changed an untargeted reward bank")
    if any(value < amount for value, amount in zip(b.before.pools, burned)):
        raise ValueError(f"{b.hash}: burn exceeds the recorded pools")
    return b.paid.pools


def ledger_rows(ledger):
    rows = []
    burns = []
    committed_pools = {}
    conversions = {}
    empty = Balance({}, {}, (0, 0, 0))
    for b in ledger.blocks.values():
        parent = empty if b.height == 1 else ledger.blocks[b.parent].paid
        if b.height != 1:
            parent = Balance(parent.bonds, parent.banks, committed_pools[b.parent])
        targets = {key for h, key in ledger.rules.burns if h == b.height}
        if targets:
            burns.append(burn_row(ledger, b, parent, targets))
        elif not matches(b.before, parent.bonds, parent.banks, parent.pools):
            raise ValueError(f"{b.hash}: input ledger differs from its parent")
        bonds, banks, pools = b.before.bonds.copy(), b.before.banks.copy(), list(b.before.pools)
        latest = conversions.get(b.parent, {}).copy()
        for a in b.actions:
            if a.kind == "ConvertFinalizerReward":
                if a.conversion is None or a.conversion[1] != latest.get(a.target, "0" * 64):
                    raise ValueError("conversion predecessor differs from branch history")
            if a.kind != "PublishHotKey":
                rows.append(observation(ledger, b, a, bonds.get(a.key), banks.get(a.target, 0)))
            if a.accepted:
                apply(a, bonds, banks, pools)
                if a.kind == "ConvertFinalizerReward":
                    latest[a.target] = a.tx
        conversions[b.hash] = latest
        accepted = [a for a in b.actions if a.accepted]
        made = {a.key for a in accepted if a.kind in ("Create", "ConvertFinalizerReward")}
        converted = {}
        for a in accepted:
            if a.kind == "ConvertFinalizerReward":
                converted[a.target] = converted.get(a.target, 0) + 1
        if b.after is not None and not matches(b.after, bonds, banks, pools, made, len(made), converted):
            raise ValueError(f"{b.hash}: wrong post-action balances, bond metadata or pools")
        if b.paid is not None:
            committed_pools[b.hash] = (after_burn_pools(parent, b, targets) if targets else b.paid.pools)
    return rows, burns
