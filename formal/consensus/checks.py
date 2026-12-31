"""Run bounded models and isolated Tenderlink or Zebra captures."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "formal/tools"))
from verify import cargo, java_env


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


def scene(name, *channels, capture_log=False, run_id=None, recorder_modes=None):
    """A separate node process and fresh files prevent cross-scene evidence."""
    with tempfile.TemporaryDirectory() as tmp:
        paths = {key: Path(tmp) / key for key in channels}
        env = {k: v for k, v in os.environ.items() if not k.endswith(("_TRACE", "_TRACE_DECISIONS"))}
        for key, mode in (recorder_modes or {}).items():
            if mode == "open-failure":
                env[key] = tmp
            elif mode != "off":
                raise ValueError(f"unknown alternate recorder mode {mode!r}")
            del paths[key]
        env.update({key: str(path) for key, path in paths.items()})
        timing = Path(tmp) / "witness.jsonl"
        env["CROSSLINK_TEST_TIMINGS"] = "off" if run_id is None else str(timing)
        if run_id is not None:
            env["CROSSLINK_TEST_RUN_ID"] = run_id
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
        if run_id is not None:
            traces["timing"] = timing.read_text(encoding="utf-8")
        return traces


def engine_capture(cases, *channels, capture_log=False, mode="on", extra=None):
    """Keep one Tenderlink test process serial so its trace records cannot interleave."""
    cwd = ROOT / "tenderlink"
    with tempfile.TemporaryDirectory() as tmp:
        paths = {key: Path(tmp) / key for key in channels}
        env = {k: v for k, v in os.environ.items() if not k.endswith(("_TRACE", "_TRACE_DECISIONS"))}
        if "TENDERLINK_TARGET_DIR" in env:
            env["CARGO_TARGET_DIR"] = env["TENDERLINK_TARGET_DIR"]
        if mode == "on":
            env.update({key: str(path) for key, path in paths.items()})
        elif mode == "open-failure":
            env.update({key: tmp for key in channels})
        elif mode != "off":
            raise ValueError(f"unknown recorder mode {mode!r}")
        env.update(extra or {})
        harness_flags = ["--nocapture"] if capture_log else []
        result = subprocess.run(
            cargo("test", "--lib", "--", "--test-threads=1", *harness_flags, *cases, cwd=cwd),
            cwd=cwd, env=env, text=True, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, timeout=1200,
        )
        def ran(case):
            if capture_log:
                return re.search(rf"^test \S+::{re.escape(case)} \.\.\. (?!ignored)",
                                 result.stdout, re.M)
            return f"::{case} ... ok" in result.stdout

        if result.returncode or not all(map(ran, cases)):
            raise SystemExit(result.stdout)
        traces = ({key: path.read_text(encoding="utf-8") for key, path in paths.items()}
                  if mode == "on" else {})
        if capture_log:
            traces["log"] = result.stdout
        return traces


def tlc(module, config, *dependencies, records=None, dfid=None, timeout=180):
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
        command = [shutil.which("tlc") or "tlc", "-workers", "1", *([] if dfid is None else ["-dfid", str(dfid)]),
                   "-config", config.name, target.name]
        try:
            return subprocess.run(command, cwd=tmp, env=java_env(tmp), text=True, stdout=subprocess.PIPE,
                                  stderr=subprocess.STDOUT, timeout=timeout)
        except subprocess.TimeoutExpired as error:
            try:
                parent = Path(os.environ.get("FORMAL_EVIDENCE_DIR", ROOT / "zebra-crosslink/target"))
                parent.mkdir(parents=True, exist_ok=True)
                saved = Path(tempfile.mkdtemp(prefix="tlc-timeout-", dir=parent))
                for source in Path(tmp).iterdir():
                    if source.suffix in (".tla", ".cfg"):
                        shutil.copyfile(source, saved / source.name)
                output = error.stdout or ""
                if isinstance(output, bytes):
                    output = output.decode("utf-8", errors="replace")
                (saved / "tlc.log").write_text(output, encoding="utf-8")
                (saved / "timeout.json").write_text(json.dumps({
                    "command": command, "timeout_seconds": error.timeout,
                    "records": len(records) if hasattr(records, "__len__") else None,
                }, indent=2) + "\n", encoding="utf-8")
                error.add_note(f"TLC replay inputs and partial output preserved at {saved}")
            except OSError as save_error:
                error.add_note(f"Could not preserve TLC replay evidence: {save_error}")
            raise


def check_lean_file(path, theorems):
    """Kernel-check a standalone module and audit its named theorem dependencies."""
    directory = ROOT / "tenderlink/formal"
    sys.path.insert(0, str(directory))
    from check_lean import audit

    source = path.read_text(encoding="utf-8")
    if re.findall(r"^#print axioms (\S+)", source, re.M) != list(theorems):
        raise ValueError(f"{path.name}: expected axiom declarations for {theorems}")
    result = subprocess.run(["lean", str(path)], cwd=directory, text=True,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=120)
    print(result.stdout, end="")
    if result.returncode:
        raise SystemExit(f"Lean failed to check {path.name}")
    audit(path.name, source, result.stdout)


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
