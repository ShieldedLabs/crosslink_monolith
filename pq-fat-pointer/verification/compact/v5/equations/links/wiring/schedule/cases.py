"""Deterministic 32-byte identity, 48-byte key and 80-byte hint cases."""
from pathlib import Path
samples = [bytes(160), bytes([255])*160, bytes(range(160)), bytes(range(159,-1,-1)),
           bytes(32) + bytes([255])*128, bytes(range(32))*5,
           bytes.fromhex("aa55")*80, bytes.fromhex("55aa")*80]
for shift in [0,1,2,3,4,5,6,7]:
    samples.append(
                   bytes((((i*i+37*i+17) >> (shift%5)) ^ (19*shift)) & 255 for i in range(160)))
Path("cases.tsv").write_text("".join(" ".join(map(str,bs))+"\n" for bs in samples))
