"""Independent known answer for the zfinv2 text form.

bech32m: the BIP 350 reference code (sipa/bech32 ref/python/segwit_addr.py: bech32_polymod,
bech32_hrp_expand, bech32_create_checksum, bech32_encode, convertbits), with BECH32M_CONST
0x2bc830a3 and no 90-character limit (ZIP 316's extension). BLAKE3: Python's `blake3` 1.0.12.
Address: K of BLINCS's published KAT key tagged 0x04, r the first passing candidate of cold seed
0x33 x 32 on chain 0x11 x 32 (identity/tests.rs), version byte 0x02.

Run: python3 -m pip install blake3==1.0.12 && python3 zfin_address_kat.py
"""
import blake3

CHARSET = "qpzry9x8gf2tvdw0s3jn54khce6mua7l"
BECH32M_CONST = 0x2BC830A3


def bech32_polymod(values):
    generator = [0x3B6A57B2, 0x26508E6D, 0x1EA119FA, 0x3D4233DD, 0x2A1462B3]
    chk = 1
    for value in values:
        top = chk >> 25
        chk = (chk & 0x1FFFFFF) << 5 ^ value
        for i in range(5):
            chk ^= generator[i] if ((top >> i) & 1) else 0
    return chk


def bech32_hrp_expand(hrp):
    return [ord(x) >> 5 for x in hrp] + [0] + [ord(x) & 31 for x in hrp]


def bech32_create_checksum(hrp, data):
    values = bech32_hrp_expand(hrp) + data
    polymod = bech32_polymod(values + [0, 0, 0, 0, 0, 0]) ^ BECH32M_CONST
    return [(polymod >> 5 * (5 - i)) & 31 for i in range(6)]


def bech32_encode(hrp, data):
    combined = data + bech32_create_checksum(hrp, data)
    return hrp + "1" + "".join([CHARSET[d] for d in combined])


def convertbits(data, frombits, tobits, pad=True):
    acc = 0
    bits = 0
    ret = []
    maxv = (1 << tobits) - 1
    for value in data:
        acc = (acc << frombits) | value
        bits += frombits
        while bits >= tobits:
            bits -= tobits
            ret.append((acc >> bits) & maxv)
    if pad and bits:
        ret.append((acc << (tobits - bits)) & maxv)
    return ret


def dk(context, material, n=32):
    return blake3.blake3(material, derive_key_context=context).digest(length=n)


PK = bytes.fromhex("a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebf6f0a0da6f408a013220ab7bbba9c00bb")
CHAIN = bytes([0x11]) * 32
K = dk("Crosslink cold key v1", b"\x04" + PK)
R = bytes.fromhex("f19dcdc3923a90100fb96021b737c547")
stamp = dk("Crosslink zfin v2", CHAIN + K + R)
assert stamp[0] == 0 and stamp[1] == 0 and stamp[2] & 0xF0 == 0
identity = dk("Crosslink identity v1", CHAIN + K + dk("Crosslink intent v1", R))
print("K", K.hex())
print("identity", identity.hex())
payload = bytes([2]) + K + R
for hrp in ["zfin", "zfintest", "zfinregtest"]:
    text = bech32_encode(hrp, convertbits(payload, 8, 5))
    print(hrp, len(text), text)
