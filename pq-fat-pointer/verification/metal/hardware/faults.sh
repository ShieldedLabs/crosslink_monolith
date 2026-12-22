#!/bin/bash
# Build a disposable copy of the engine whose Metal host fails on request, for faults.py.
#
#   faults.sh NEW_ABSOLUTE_DIRECTORY
#
# Every Metal allocation, copy, registration and command completion of the host goes
# through engine/metal/src/checked.rs. In the copy only, each of those four functions
# first asks a counter whether to report failure, chosen by CROSSLINK_TEST_FAULT:
#   count        print one `faultpoint KIND INDEX` line per call, fail nothing
#   KIND:N       fail the Nth call of KIND (allocate, copy, register, completed)
#   KIND:N+      fail the Nth call of KIND and every later one
# A failed `completed` still waits for the command, as the real function does, and then
# reports failure. The checkout is not edited and nothing is added to production.
set -eu
here=$(cd "$(dirname "$0")" && pwd -P)
root=$(cd "$here/../../.." && pwd -P)
case "${1:-}" in /*) ;; *) echo "usage: faults.sh NEW_ABSOLUTE_DIRECTORY" >&2; exit 2;; esac
mkdir -- "$1"
work=$(cd "$1" && pwd -P)
mkdir "$work/src"
cd "$root"
git ls-files -z -- engine blincs lean native-blake3 statement formal | tar -cf - --null -T - | tar -xf - -C "$work/src"
cd "$work/src/engine"
if [ -d "$root/engine/upstream/.git" ]; then export LEANVM_SOURCE="$root/engine/upstream"; fi
bash setup.sh > "$work/setup.log" 2>&1
python3 -B - metal/src/checked.rs <<'PY'
from pathlib import Path
import sys
path = Path(sys.argv[1])
src = path.read_text()
def once(old, new):
    global src
    if src.count(old) != 1:
        raise SystemExit(f"unexpected source for: {old[:50]!r}")
    src = src.replace(old, new)
once("pub(super) fn allocate(\n    device: &DeviceRef,\n    len: u64,\n    options: MTLResourceOptions,\n) -> Option<Buffer> {\n",
     "pub(super) fn allocate(\n    device: &DeviceRef,\n    len: u64,\n    options: MTLResourceOptions,\n) -> Option<Buffer> {\n    if fault::hit(0) {\n        return None;\n    }\n")
once("    len: u64,\n    options: MTLResourceOptions,\n) -> Option<Buffer> {\n    unsafe {\n        owned(\n            msg_send![device, newBufferWithBytes:bytes length:len options:options],",
     "    len: u64,\n    options: MTLResourceOptions,\n) -> Option<Buffer> {\n    if fault::hit(1) {\n        return None;\n    }\n    unsafe {\n        owned(\n            msg_send![device, newBufferWithBytes:bytes length:len options:options],")
once("    let options = MTLResourceOptions::StorageModeShared;\n    let none = std::ptr::null::<c_void>();\n",
     "    if fault::hit(2) {\n        return None;\n    }\n    let options = MTLResourceOptions::StorageModeShared;\n    let none = std::ptr::null::<c_void>();\n")
once("    command.wait_until_completed();\n",
     "    command.wait_until_completed();\n    if fault::hit(3) {\n        return None;\n    }\n")
src += '''
// TEST COPY ONLY: written by verification/metal/hardware/faults.sh.
mod fault {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static SEEN: [AtomicUsize; 4] = [AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0)];
    const KINDS: [&str; 4] = ["allocate", "copy", "register", "completed"];
    pub(super) fn hit(kind: usize) -> bool {
        let n = SEEN[kind].fetch_add(1, Ordering::SeqCst);
        let Ok(spec) = std::env::var("CROSSLINK_TEST_FAULT") else { return false };
        if spec == "count" {
            eprintln!("faultpoint {} {n}", KINDS[kind]);
            return false;
        }
        let Some((name, index)) = spec.split_once(':') else { return false };
        if name != KINDS[kind] {
            return false;
        }
        let fire = match index.strip_suffix('+') {
            Some(from) => from.parse::<usize>().is_ok_and(|from| n >= from),
            None => index.parse::<usize>().is_ok_and(|at| n == at),
        };
        if fire {
            eprintln!("fault injected {} {n}", KINDS[kind]);
        }
        fire
    }
}
'''
path.write_text(src)
PY
export CARGO_TARGET_DIR="$work/target" CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
cargo build --offline --locked --release --bin crosslink-engine > "$work/build.log" 2>&1
diff -r "$root/engine/metal/src" "$work/src/engine/metal/src" > "$work/instrumentation.diff" || true
test "$(grep -c '^diff' "$work/instrumentation.diff")" = 1
echo "$work/target/release/crosslink-engine"
