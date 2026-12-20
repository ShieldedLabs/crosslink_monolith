#!/usr/bin/env python3
"""Time two signed votes and their parent. Recheck every output in a new process."""
import argparse
import csv
import hashlib
from pathlib import Path
import re
import subprocess
import tempfile

from bench_resources import limit_address_space, measure


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def metrics(log):
    return dict(re.findall(r"(\w+)=([0-9.]+)", log))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path, help="new directory for proofs, statements and CSV")
    parser.add_argument("--engine", default="target/release/crosslink-engine")
    parser.add_argument("--fixture", default="../statement/target/release/examples/fixture")
    parser.add_argument("--signatures", type=int, default=1024)
    parser.add_argument("--passes", type=int, default=5, help="fresh runs per height")
    args = parser.parse_args()
    require(1 <= args.signatures <= 1024 and args.passes > 0, "invalid benchmark size")
    limit_address_space()
    out = args.out
    out.mkdir()
    heights = (10, 11)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        public = {h: out / f"h{h}.public" for h in heights}
        batches = {h: root / f"h{h}.batch" for h in heights}
        with (out / "batches.sha256").open("w") as hashes:
            for h in heights:
                subprocess.run([args.fixture, str(args.signatures), batches[h], public[h], str(h)],
                               check=True)
                digest = hashlib.sha256(batches[h].read_bytes()).hexdigest()
                print(digest, batches[h].name, sep="  ", file=hashes)
        require(public[10].read_bytes() != public[11].read_bytes(), "identical votes")
        children = {h: out / f"h{h}.proof" for h in heights}

        def trial(kind, i, orders):
            flat = kind == "flat"
            many = len(orders) > 1
            command = [args.engine, kind, "prove-many" if many else "prove"]
            if many and not flat:
                command.append("2")
            proofs = [root / f"proof-{j}" for j in range(len(orders))]
            for proof, order in zip(proofs, orders):
                if flat:
                    command.extend([batches[order[0]], proof])
                else:
                    command.append(proof)
                    for h in order:
                        command.extend([public[h], children[h]])
            log, wall, peak, faults = measure(command, root)
            if flat:
                records = [metrics(line) for line in log.splitlines() if "hash_s=" in line]
            else:
                records = [metrics(part) for part in re.split(r"(?=^setup_ms=)", log, flags=re.M)[1:]]
            require(len(records) == len(orders), log)
            for j, (proof, order, record) in enumerate(zip(proofs, orders, records), 1):
                if flat:
                    require(int(record["signatures"]) == args.signatures, log)
                    require(int(record["calls"]) == 561 * args.signatures, log)
                    saved = children[order[0]]
                    verify = [args.engine, kind, "verify", public[order[0]], proof]
                else:
                    require(record["children"] == "2", log)
                    if many:
                        require(int(record["job"]) == j, log)
                    saved = out / ("parent.proof" if order == heights else "reversed.proof")
                    verify = [args.engine, kind, "verify", proof, *(public[h] for h in order)]
                checked, vwall, _, _ = measure(verify, root)
                verified = metrics(checked)
                data = proof.read_bytes()
                require(len(data) == int(record["bytes"]) == int(verified["bytes"]), checked)
                if saved.exists():
                    require(data == saved.read_bytes(), f"proof mismatch at {saved}")
                else:
                    saved.write_bytes(data)
                proof.unlink()
                row = dict(phase=("first" if j == 1 else "warm") if many else "fresh",
                           trial=i, job=j, jobs=len(orders), heights="-".join(map(str, order)),
                           process_us=wall, peak_kib=peak, minor_faults=faults,
                           separate_verify_ms=verified["verify_ms"], verify_process_us=vwall)
                writer.writerow(row | {k: record[k] for k in fields})
                csvfile.flush()
                print(kind, row["phase"], i, row["heights"], record.get("prove_s",
                      record.get("prove_ms")), "s" if flat else "ms", flush=True)

        common = "phase trial job jobs heights process_us peak_kib minor_faults separate_verify_ms verify_process_us"
        for kind in ("flat", "merge"):
            if kind == "flat":
                fields = "signatures calls words bytes prep_s commit_s hash_s links_s open_s prove_s verify_ms"
            else:
                fields = "children mu bytes setup_ms prep_ms auth_ms prove_ms merge_with_check_ms verify_ms"
            fields = fields.split()
            with (out / f"{kind}.csv").open("w", newline="") as csvfile:
                writer = csv.DictWriter(csvfile, (common.split() + fields), lineterminator="\n")
                writer.writeheader()
                for i in range(1, args.passes + 1):
                    a, b = heights if i % 2 else heights[::-1]
                    if kind == "flat":
                        trial(kind, i, [(a,)])
                        trial(kind, i, [(b,)])
                    else:
                        trial(kind, 2 * i - 1, [heights])
                        trial(kind, 2 * i, [heights])
                for i in range(1, args.passes + 1):
                    order = heights if i % 2 else heights[::-1]
                    if kind == "flat":
                        trial(kind, i, [(h,) for h in (*order, order[0])])
                    else:
                        trial(kind, i, [order, order[::-1], order])


if __name__ == "__main__":
    main()
