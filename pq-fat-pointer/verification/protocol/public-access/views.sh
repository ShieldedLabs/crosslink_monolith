#!/usr/bin/env bash
# Compare only the public view, using the fresh build produced by kernel.sh.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
work=$(realpath -e "${1:?expected replay workspace}")
fixtures=$(realpath -e "${2:?expected M3 fixtures}")
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN LEAN_PATH
ELAN_TOOLCHAIN=$(<"$work/formal/lean-toolchain")
bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH" LEAN_NUM_THREADS=6 RUST_MIN_STACK=8388608 RAYON_NUM_THREADS=6
LEAN_PATH="$work/formal:$(cat "$work/formal/lean.path")"
export CARGO_BUILD_JOBS=6 CARGO_NET_OFFLINE=true
cmp "$here/ViewCases.lean" "$work/formal/ViewCases.lean"
bash "$here/driver.sh" "$work/trace"
(
    ulimit -c 0
    ulimit -v 8388608
    python3 -B "$here/public.py" "$bin/lean" "$work/trace/dump" "$fixtures" "$work"
) | tee "$work/views.log"
