"""Measure the component breakdown of an additional, separate Intel merge sample."""
import csv
import hashlib
from pathlib import Path
import re
import sys
import tempfile

from bench_resources import limit_address_space, measure


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def metrics(cmd, tmp):
    log, wall, peak, _ = measure(cmd, tmp)
    if not 0 < peak <= 8 * 1024**2:
        raise ValueError(f"unexpected peak RSS {peak}")
    return dict(re.findall(r"(\w+)=([0-9.]+)", log)), wall, peak


def main():
    limit_address_space()
    prover, verifier, refs, report = map(Path, sys.argv[1:])
    prover, verifier = prover.resolve(strict=True), verifier.resolve(strict=True)
    if sha(prover) == sha(verifier):
        raise ValueError("use a separate verification build")
    known = dict(line.split()[::-1] for line in (refs / "full.sha256").read_text().splitlines())
    left, right = refs / "h10.public", refs / "h11.public"
    p1, p2 = refs / "h10.proof", refs / "h11.proof"
    for path in [left, right, p1, p2]:
        if sha(path) != known[path.name]:
            raise ValueError(f"mismatched input {path}")
    fields = ("children mu setup_ms prep_ms commit_ms hash_ms links_ms open_ms "
              "auth_ms prove_ms merge_with_check_ms verify_ms bytes").split()
    with report.open("x", newline="") as target:
        for i in range(1, 81):
            with tempfile.TemporaryDirectory() as tmp:
                out = Path(tmp) / "parent.proof"
                data, wall, peak = metrics([prover, "merge", "prove", out, left, p1, right, p2], tmp)
                if data["children"] != "2" or data["mu"] != "27" or \
                        sha(out) != known["parent.proof"]:
                    raise ValueError(f"unexpected parent on trial {i}")
                checked, elapsed, _ = metrics([verifier, "merge", "verify", out, left, right], tmp)
                if not int(checked["bytes"]) == int(data["bytes"]) == out.stat().st_size:
                    raise ValueError(f"length mismatch on trial {i}")
                row = dict(trial=i, **{key: data[key] for key in fields},
                           process_us=wall, peak_kib=peak, separate_verify_ms=checked["verify_ms"],
                           verify_process_us=elapsed, sha256=sha(out))
                if i == 1:
                    writer = csv.DictWriter(target, fieldnames=row)
                    writer.writeheader()
                writer.writerow(row)
                target.flush()


if __name__ == "__main__":
    main()
