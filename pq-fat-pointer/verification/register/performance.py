"""Recompute the frozen Intel flat baseline from the original paired trials.

Only the historical run is described. No execution or new performance claim
is implied by successfully validating a record.
"""
from __future__ import annotations

from decimal import Decimal
import hashlib
from pathlib import Path
import runpy
from statistics import median
import subprocess


def files() -> list[str]:
    """Only the files that determine this one reported configuration."""
    return [f"engine/measurements/whir-tiles/{experiment}-{file}"
            for experiment in ("x64", "x64-swapped") for file in ("flat.csv", "host.txt")]


def origins(project: Path, base: dict) -> dict[str, str]:
    """Do not accept a different experiment under a stable benchmark name."""
    paths = files() + ["engine/check-blake3.py", "engine/measurements/blake3/full.sha256"]
    pins = {}
    for path in paths:
        original = subprocess.check_output(
            ["git", "show", base["revision"] + ":pq-fat-pointer/" + path], cwd=project)
        if (project / path).read_bytes() != original:
            raise ValueError(f"The frozen Intel benchmark changed in {path}")
        pins[path] = hashlib.sha256(original).hexdigest()
    return pins


def measurement(project: Path, base: dict) -> dict:
    manifest = base["measurement"]
    pins = origins(project, base)
    # Use the original project's trial order, proof digest, size and RSS
    # checks on the two *flat* CSVs. The second series swaps the labels.
    bench = runpy.run_path(str(project / "engine/check-blake3.py"))
    directory = project / manifest["source"]
    if directory != project / "engine/measurements/whir-tiles":
        raise ValueError("Unrecognised measurement source")
    vectors = bench["vectors"](project / "engine/measurements/blake3")
    manifests = {"reference": vectors, "blake3": vectors}
    primary = bench["hashes"](directory, "x64")
    reverse = bench["hashes"](directory, "x64-swapped")
    if (len(set(primary.values())) != 2 or primary["blake3"] != manifest["binary_sha256"]
            or reverse != {"reference": primary["blake3"], "blake3": primary["reference"]}):
        raise ValueError("Expected both orders of the same two executables")
    rows = []
    for key, label in (("x64", "blake3"), ("x64-swapped", "reference")):
        host = (directory / (key + "-host.txt")).read_text().splitlines()
        if (base["binary_revision"] not in host or
                not any(line.startswith("rustc " + manifest["rustc"] + " ") for line in host)):
            raise ValueError("Unexpected compiler or measured source revision")
        rows.extend(bench["read"](directory, key, "flat", manifests)[label])

    prove = [Decimal(row["prove_s"]) for row in rows]
    wall = [Decimal(row["process_us"]) / 1000000 for row in rows]
    verify = [Decimal(row["separate_verify_ms"]) for row in rows]
    measured = {
        "rows_per_build": len(rows),
        "signatures": 1024,
        "prove_seconds": median(prove),
        "wall_seconds": median(wall),
        "verify_ms": median(verify),
        "max_prove_seconds": max(prove),
        "max_wall_seconds": max(wall),
        "max_verify_ms": max(verify),
        "proof_sizes": sorted({int(row["bytes"]) for row in rows}),
        "peak_rss_kib": max(int(row["peak_kib"]) for row in rows),
        "misses_proving": sum(t > 5 for t in prove),
        "misses_wall": sum(t > 5 for t in wall),
    }
    for name, actual in measured.items():
        expected = manifest[name]
        if isinstance(actual, Decimal):
            expected = Decimal(str(expected))
        if actual != expected:
            raise ValueError(f"Intel baseline mismatch in {name}. Expected {expected}, saw {actual}")
    return {"measured": base["binary_revision"], "source": base["revision"],
            "files": pins, "profile": manifest}
