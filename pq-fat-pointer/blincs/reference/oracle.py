"""Checks cases or vectors with the Python verifier of servil-software-factory/blincs.

python -I oracle.py <their reference folder> <a CASES file of tests/vectors.rs, or a .json of vectors>
"""

import json
import sys
from pathlib import Path


def cases(path):
    text = Path(path).read_text()
    if path.endswith(".json"):
        for vector in json.loads(text):
            yield "1", {name: vector[name] for name in ("vk", "ctx", "msg", "sig")}
    else:
        for line in text.splitlines():
            valid, *fields = line.split(" ")
            yield valid, dict(field.split("=") for field in fields)


sys.path.insert(0, sys.argv[1])
import blincs  # noqa: E402

counts = [0, 0]
for number, (valid, fields) in enumerate(cases(sys.argv[2])):
    arguments = {name: bytes.fromhex(value) for name, value in fields.items()}
    if blincs.verify(**arguments) != (valid == "1"):
        sys.exit(f"case {number}: expected {valid}")
    counts[int(valid)] += 1
print(f"{counts[1]} accepted and {counts[0]} rejected, as expected")
