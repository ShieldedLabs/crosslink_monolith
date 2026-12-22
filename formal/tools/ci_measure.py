"""Run every strict FV tier in one CI shard and record per-property wall time."""

import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import platform
import subprocess
import sys
import time

import verify


ROOT = Path(__file__).resolve().parents[2]
GROUPS = {
    "seed": ["NET-S001"],
    "fork": list(verify.FORK_RULES),
    "engine": list(verify.TENDERLINK),
}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("group", choices=GROUPS)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)

    started = time.monotonic()
    rows = []
    for index, prop in enumerate(GROUPS[args.group], 1):
        print(f"[{index}/{len(GROUPS[args.group])}] START {prop}", flush=True)
        began = time.monotonic()
        log = args.out / f"{prop}.log"
        with log.open("w", encoding="utf-8") as stream:
            result = subprocess.run(
                [sys.executable, "-B", "formal/tools/verify.py", "--property", prop,
                 "--tier", "all", "--strict"],
                cwd=ROOT, stdout=stream, stderr=subprocess.STDOUT, check=False,
            )
        seconds = round(time.monotonic() - began, 3)
        rows.append({"property": prop, "exit": result.returncode, "seconds": seconds})
        print(f"[{index}/{len(GROUPS[args.group])}] END {prop} "
              f"exit={result.returncode} seconds={seconds}", flush=True)
        if result.returncode:
            print(f"--- Last 80 lines of {log} ---", flush=True)
            print("\n".join(log.read_text(encoding="utf-8", errors="replace").splitlines()[-80:]),
                  flush=True)

    report = {
        "group": args.group,
        "commit": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
        "finished_utc": datetime.now(timezone.utc).isoformat(),
        "runner": os.environ.get("RUNNER_NAME"),
        "platform": platform.platform(),
        "cache": "cold Cargo target; GitHub runner tool caches may be warm",
        "seconds": round(time.monotonic() - started, 3),
        "properties": rows,
    }
    (args.out / "timings.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with Path(summary).open("a", encoding="utf-8") as stream:
            stream.write(f"\n## FV {args.group}: {report['seconds']:.1f} s\n\n")
            stream.write("| Property | Result | Seconds |\n| --- | --- | ---: |\n")
            for row in rows:
                stream.write(f"| {row['property']} | {'PASS' if row['exit'] == 0 else 'FAIL'} "
                             f"| {row['seconds']:.1f} |\n")
    return int(any(row["exit"] != 0 for row in rows))


if __name__ == "__main__":
    sys.exit(main())
