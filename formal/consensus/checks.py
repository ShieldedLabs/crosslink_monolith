"""Run bounded models and isolated Tenderlink or Zebra captures."""

import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "formal/tools"))
from verify import cargo


def tla(value):
    """Serialize small, typed observations. Never interpolate arbitrary trace text into TLA+."""
    if isinstance(value, bool):
        return str(value).upper()
    if isinstance(value, int) and 0 <= value < 2**31:
        return str(value)
    if isinstance(value, str) and re.fullmatch(r"[A-Za-z0-9_:?-]+", value):
        return f'"{value}"'
    if isinstance(value, (tuple, list)):
        return "<<" + ", ".join(map(tla, value)) + ">>"
    if isinstance(value, dict) and value and all(re.fullmatch(r"[A-Za-z][A-Za-z0-9_]*", k) for k in value):
        return "[" + ", ".join(f"{k} |-> {tla(v)}" for k, v in value.items()) + "]"
    raise ValueError(f"unsupported TLA+ value: {value!r}")


def scene(name, *channels, capture_log=False):
    """A separate node process and fresh files prevent cross-scene evidence."""
    with tempfile.TemporaryDirectory() as tmp:
        paths = {key: Path(tmp) / key for key in channels}
        env = {k: v for k, v in os.environ.items() if not k.endswith(("_TRACE", "_TRACE_DECISIONS"))}
        env.update({key: str(path) for key, path in paths.items()})
        env["CROSSLINK_TEST_TIMINGS"] = "off"
        # These debug BFT scenes can exhaust Rust's default worker stack.
        # Match the node's 16 MiB budget only in the isolated test process.
        if "CHOICE_TRACE" in channels or "ROUND_TRACE" in channels:
            env.setdefault("RUST_MIN_STACK", str(16 * 1024 * 1024))
        result = subprocess.run(
            cargo("test", "-p", "zebrad", "--test", "crosslink", f"crosslink_{name}",
                  "--", "--exact", "--nocapture"),
            cwd=ROOT / "zebra-crosslink", env=env, text=True, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, timeout=1800,
        )
        if result.returncode:
            raise SystemExit(result.stdout)
        if any(not p.is_file() or not p.stat().st_size for p in paths.values()):
            raise ValueError(f"{name}: missing or empty trace")
        traces = {key: p.read_text(encoding="utf-8") for key, p in paths.items()}
        if capture_log:
            traces["log"] = result.stdout
        return traces


def engine_capture(cases, *channels):
    """Keep one Tenderlink test process serial so its trace records cannot interleave."""
    cwd = ROOT / "tenderlink"
    with tempfile.TemporaryDirectory() as tmp:
        paths = {key: Path(tmp) / key for key in channels}
        env = {k: v for k, v in os.environ.items() if not k.endswith(("_TRACE", "_TRACE_DECISIONS"))}
        if "TENDERLINK_TARGET_DIR" in env:
            env["CARGO_TARGET_DIR"] = env["TENDERLINK_TARGET_DIR"]
        env.update({key: str(path) for key, path in paths.items()})
        result = subprocess.run(
            cargo("test", "--lib", "--", "--test-threads=1", *cases, cwd=cwd),
            cwd=cwd, env=env, text=True, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, timeout=1200,
        )
        if result.returncode or not all(f"::{case} ... ok" in result.stdout for case in cases):
            raise SystemExit(result.stdout)
        return {key: path.read_text(encoding="utf-8") for key, path in paths.items()}


def tlc(module, config, *dependencies, records=None, dfid=None):
    """Check a module or its specialization to one sequence of observed records."""
    with tempfile.TemporaryDirectory() as tmp:
        for path in (module, config, *dependencies):
            shutil.copy(path, tmp)
        target = module
        if records is not None:
            if not records:
                raise ValueError("no observations to replay")
            data = ",\n".join(records)
            target = Path(tmp) / "Replay.tla"
            target.write_text(f"---- MODULE Replay ----\nEXTENDS {module.stem}\n"
                              f"Observations == <<\n{data}\n>>\n====\n", encoding="utf-8")
        return subprocess.run(
            ["tlc", "-workers", "1", *([] if dfid is None else ["-dfid", str(dfid)]),
             "-config", config.name, target.name],
            cwd=tmp, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=180,
        )


def expect(result, label, *, violation=None, states=None):
    """A syntax error, crash or unrelated invariant failure never counts as a caught fault."""
    if violation:
        ok = result.returncode == 12 and f"Invariant {violation} is violated" in result.stdout
        detail = "fault detected"
    else:
        ok = result.returncode == 0 and "Model checking completed. No error has been found." in result.stdout
        counts = re.search(r"(\d+) states generated, (\d+) distinct states found", result.stdout)
        ok = ok and counts and int(counts[2]) > 0 and (states is None or int(counts[2]) == states)
        detail = f"{counts[2]} states" if counts else "missing state count"
    if not ok:
        raise SystemExit(f"{result.stdout}\nUnexpected TLC result for {label}")
    print(f"{label}: {detail}", flush=True)
