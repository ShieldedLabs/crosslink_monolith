"""Local certificate-root experiment. No consensus field or proof format uses these bytes."""

from dataclasses import dataclass
from hashlib import blake2b
from typing import Literal


@dataclass(frozen=True)
class Tree:
    """Immutable frontier. A fork appends to its own parent, never to the last arrival."""

    chain: Literal["PoW", "BFT"]
    count: int = 0
    peaks: tuple[bytes, ...] = ()

    def _hash(self, tag, data):
        return blake2b(tag + data, digest_size=32, person=b"CLtrial" + self.chain.encode()).digest()

    def append(self, certificate):
        """A leaf uses dev's 32-byte commitment to the entire pointer."""
        if len(certificate) != 32:
            raise ValueError("expected a certificate commitment")
        size = self.count
        peaks = list(self.peaks)
        carry = self._hash(b"\x00", certificate)
        while size & 1:
            carry = self._hash(b"\x01", peaks.pop() + carry)
            size >>= 1
        return Tree(self.chain, self.count + 1, (*peaks, carry))

    def root(self):
        # Combine complete left subtrees with the remaining right suffix.
        # Domain and length are bound even for an empty or single-leaf tree.
        suffix = b""
        for peak in reversed(self.peaks):
            suffix = self._hash(b"\x01", peak + suffix) if suffix else peak
        return self._hash(b"\x02", self.count.to_bytes(8, "little") + suffix).hex()
