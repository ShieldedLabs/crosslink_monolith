"""Preserve the two strict quorum tests within TLC's 32-bit arithmetic."""

from functools import lru_cache
from math import gcd


def thresholds(powers):
    """One byte per subset, indexed by its signer bit mask. Include both exact ties."""
    sums = [0]
    for w in powers:
        sums += [s+w for s in sums]
    total = sums[-1]
    return bytes((3*s > total) + (3*s > 2*total) for s in sums)


@lru_cache(maxsize=128)
def reduced(powers):
    """Use smaller weights only if every signer set retains both threshold answers."""
    total = sum(powers)
    if not powers or min(powers) <= 0 or 3 * total >= 2**64:
        raise ValueError("invalid voting power")
    unit = gcd(*powers)
    if 3 * (total // unit) < 2**31:
        return tuple(w // unit for w in powers)
    # One reward can reduce the common divisor to one. A rounded candidate
    # is only a proposal. Reject it on even one changed subset, including ties.
    if len(powers) <= 16:
        exact = thresholds(powers)
        # A few rewards can separate nearly equal seats by a single unit.
        # Reduce their common part first so those differences survive.
        base = min(powers)
        extra = tuple(w-base for w in powers)
        shifted = tuple(3 * sum(extra) + 1 + w for w in extra)
        if 3 * sum(shifted) < 2**31 and thresholds(shifted) == exact:
            return shifted
        scale = 1 << ((3 * total).bit_length() - 30)
        for q in range(scale, scale+16):
            for offset in (q//2, 0, q-1):
                smaller = tuple(max(1, (w+offset)//q) for w in powers)
                if 3 * sum(smaller) < 2**31 and thresholds(smaller) == exact:
                    return smaller
    raise ValueError("no certified small-weight representation for this roster")


def limbs(n):
    """Exact, little-endian base-65536 digits for the separate raw tally check."""
    if not 0 <= n < 2**64:
        raise ValueError("invalid power")
    return [(n >> k) & 65535 for k in (0, 16, 32, 48)]
