"""Test a guarded verbatim projection of the runtime receive cursor/class/pop.

The generated Rust file and binary exist only in a temporary directory. A
source change is a hard review failure, never a silent fallback to a model.
"""
from hashlib import sha256
from pathlib import Path
import shutil
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
SOURCE = ROOT / "tenderlink/src/engine/runtime.rs"
FIXTURE = HERE / "service_projection.rs"
MARKER = "/*__RECEIVE_SELECTION_FROM_RUNTIME__*/"
CONTEXT = (
    "        let completed = self.complete_cached_payloads(engine, config, events)?;\n"
    "        for _ in completed..config.max_receive_per_tick {\n"
)
BEGIN = "            let n = self.peers.len();\n"
END = "            let bytes = self.peers[index].pending[class].pop(false);\n"
AFTER = "            self.rx_usage[class].remove(bytes.len());\n"
POP_FRONT = (
    "    fn pop(&mut self, tail: bool) -> Vec<u8> {\n"
    "        let bytes = if tail { self.messages.pop_back() } else { self.messages.pop_front() }\n"
    "            .expect(\"nonempty receive class\");\n"
)
# Digest of exactly BEGIN..END from the runtime source at b489fcdb.
# Re-review that excerpt and the fixture before changing this pin.
EXPECTED_SHA256 = "3df2548388f274205998dfb8918efe2391f801f45fdba5a572968b828fab8eef"


def checked_selection():
    source = SOURCE.read_text(encoding="utf-8")
    if source.count(CONTEXT) != 1 or source.count(BEGIN) != 1 or source.count(END) != 1:
        raise ValueError("receive loop/selection markers are missing or ambiguous")
    if source.count(POP_FRONT) != 1:
        raise ValueError("runtime pop(false) FIFO premise changed; review the fixture")
    start = source.index(CONTEXT) + len(CONTEXT)
    if source[start:start + len(BEGIN)] != BEGIN:
        raise ValueError("receive selection does not immediately follow cached completions")
    end = source.index(END, start) + len(END)
    if source[end:end + len(AFTER)] != AFTER:
        raise ValueError("receive projection no longer ends before runtime usage accounting")
    excerpt = source[start:end]
    actual = sha256(excerpt.encode("utf-8")).hexdigest()
    if actual != EXPECTED_SHA256:
        raise ValueError(f"receive selection changed: {actual}; review source and fixture")
    return excerpt


def main():
    rustc = shutil.which("rustc")
    if rustc is None:
        raise SystemExit("rustc required for the isolated receive-selection fixture")
    fixture = FIXTURE.read_text(encoding="utf-8")
    if fixture.count(MARKER) != 1:
        raise ValueError("fixture must have exactly one projection marker")
    source = fixture.replace(MARKER, checked_selection())
    with tempfile.TemporaryDirectory(prefix="admission-selection-") as tmp:
        compiled = Path(tmp) / "selection"
        projected = Path(tmp) / "projected.rs"
        projected.write_text(source, encoding="utf-8")
        build = subprocess.run(
            [rustc, "--edition=2021", "--test", "-C", "debuginfo=0",
             str(projected), "-o", str(compiled)],
            text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=60,
        )
        if build.returncode:
            raise SystemExit(f"projected Rust compile failed:\n{build.stdout}")
        result = subprocess.run(
            [str(compiled), "--test-threads=1", "--nocapture"], text=True, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, timeout=30,
        )
        if result.returncode or "test result: ok. 5 passed; 0 failed" not in result.stdout:
            raise SystemExit(f"projected Rust fixture failed:\n{result.stdout}")
        print(f"guarded runtime selection sha256 {EXPECTED_SHA256}")
        print(result.stdout, end="")


if __name__ == "__main__":
    main()
