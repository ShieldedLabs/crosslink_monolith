"""Check accepted #418 PoW and BFT roots with an independent padded-tree rebuild."""
from hashlib import blake2b
from pathlib import Path
import sys

ZERO = bytes(32)
def H(tag, *data):
    return blake2b(b"".join(data), digest_size=32, person=tag).digest()

def root(layer, leaves):
    tag = b"ZcashCLPoWFPNode" if layer == "PoW" else b"ZcashCLBFTFPNode"
    empty = [ZERO]
    for _ in range(32):
        empty.append(H(tag, empty[-1], empty[-1]))
    nodes = [H(b"ZcashCLFPLeafV01", bytes.fromhex(leaf)) for leaf in leaves]
    for level in range(32):
        nodes = [H(tag, nodes[i], nodes[i+1] if i+1 < len(nodes) else empty[level])
                 for i in range(0, len(nodes), 2)]
    return (nodes or [empty[32]])[0].hex()

def check(rows):
    pow_tree, bft_tree = {}, []
    checked = 0
    for line in rows.splitlines():
        f = line.split()
        if not f:
            continue
        if f[:2] == ["PointerHistory", "1"]:
            bft_tree = []
            continue
        if f[0] == "PoW":
            _, height, block, parent, pointer, kd, sd, signers, count, leaf, claimed, hist, auth, commitment = f
            leaves = pow_tree.get(parent, [])
            if leaf != "-":
                if int.from_bytes(bytes.fromhex(leaf)[32:36], "little") != int(pointer.split(":")[1]):
                    raise ValueError("wrong cited height")
                if bytes.fromhex(leaf)[76:].hex() != sd:
                    raise ValueError("wrong signature digest")
                preimage = bytes.fromhex(leaf)
                if preimage[:32].hex() != pointer.split(":")[0]:
                    raise ValueError("wrong TFC digest")
                round_word = int.from_bytes(preimage[40:44], "little")
                if round_word != (int(pointer.split(":")[2]) | (1 << 31)):
                    raise ValueError("wrong round")
                if sum(byte.bit_count() for byte in preimage[44:76]) != (0 if signers == "-" else len(signers.split(","))):
                    raise ValueError("wrong signer count")
                if not leaves or leaves[-1] != leaf:
                    leaves = [*leaves, leaf]
            if len(leaves) != int(count) or root("PoW", leaves) != claimed:
                raise ValueError("wrong PoW root")
            crosslink = H(b"ZcashCLHistoryV1", bytes.fromhex(claimed), ZERO)
            # Below the upgrade's activation height a branch has no certificates and ends in zeros, as in ZIP 244.
            ends = [crosslink] if leaves else [crosslink, ZERO]
            if commitment not in [H(b"ZcashBlockCommit", bytes.fromhex(hist), bytes.fromhex(auth), end).hex() for end in ends]:
                raise ValueError("wrong outer block commitment")
            if block in pow_tree and pow_tree[block] != leaves:
                raise ValueError("same block changed its history")
            pow_tree[block] = leaves
            checked += 1
        elif f[0] == "BFT":
            _, height, tfc, snapshot, version, pointer, kd, sd, signers, count, leaf, claimed, signed = f
            if leaf != "-":
                preimage = bytes.fromhex(leaf)
                if preimage[:32].hex() != pointer.split(":")[0] or preimage[76:].hex() != sd:
                    raise ValueError("wrong BFT leaf")
                if not bft_tree or bft_tree[-1] != leaf:
                    bft_tree.append(leaf)
            if len(bft_tree) != int(count) or root("BFT", bft_tree) != claimed or claimed != signed:
                raise ValueError("wrong BFT root")
            checked += 1
        elif f[0] == "Restore":
            _, block, count, leaf, claimed = f
            if block not in pow_tree or len(pow_tree[block]) != int(count) or root("PoW", pow_tree[block]) != claimed:
                raise ValueError("wrong restored frontier")
            checked += 1
        else:
            raise ValueError("unknown trace row")
    if not checked:
        raise ValueError("empty trace")
    return checked

if __name__ == "__main__":
    for path in map(Path, sys.argv[1:]):
        print(path, check(path.read_text()))
