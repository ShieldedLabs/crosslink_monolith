#!/usr/bin/env bash
# Exercise the Clay callback lifetime paths and the GUI renderer on a headless macOS host.
set -euo pipefail

frames=${1:-10000}
root=$(cd "$(dirname "$0")/.." && pwd)
out=${MACOS_DEBUG_OUT:-"$root/macos-debug"}
bin="$root/zebra-gui/target/release-iter/zebra-gui"

if [ "$(uname -s)" != Darwin ]; then
    echo "macos-issue-395.sh must run on macOS" >&2
    exit 2
fi
case "$frames" in
    ''|*[!0-9]*) echo "frames must be a positive integer" >&2; exit 2 ;;
    0) echo "frames must be a positive integer" >&2; exit 2 ;;
esac

mkdir -p "$out"
{
    sw_vers
    uname -a
    sysctl -n machdep.cpu.brand_string 2>/dev/null || true
    rustc --version
    cargo --version
} | tee "$out/environment.txt"

echo "Running Clay callback ownership tests"
cargo test --manifest-path "$root/clay-rs/Cargo.toml" --lib 2>&1 \
    | tee "$out/clay-tests.log"

echo "Building the standalone GUI"
bash "$root/zebra-gui/gui.sh" build 2>&1 | tee "$out/gui-build.log"

echo "Rendering $frames frames without opening a window"
ZEBRA_GUI_SCRIPT="bench $frames" ZEBRA_GUI_OUT="$out/gui" "$bin" --scene default 2>&1 \
    | tee "$out/headless-bench.log"

# `leaks -atExit` starts the program itself, then inspects unreachable allocations before
# process teardown. Malloc stack logging makes leaked allocations actionable in the report.
echo "Running Apple's leak detector over another $frames headless frames"
set +e
MallocStackLogging=1 MallocStackLoggingNoCompact=1 \
    ZEBRA_GUI_SCRIPT="bench $frames" ZEBRA_GUI_OUT="$out/leaks-gui" \
    leaks -atExit -- "$bin" --scene default >"$out/leaks.log" 2>&1
leaks_status=$?
set -e
cat "$out/leaks.log"

leaks_summary=$(grep -E 'Process [0-9]+: [0-9]+ leaks? for [0-9]+ total leaked bytes|[0-9]+ leaks? for [0-9]+ total leaked bytes' "$out/leaks.log" \
    | tail -1 || true)
{
    echo "frames=$frames"
    echo "leaks_exit_status=$leaks_status"
    if [ -n "$leaks_summary" ]; then echo "$leaks_summary"; else echo "leaks_summary=not found"; fi
} | tee "$out/summary.txt"

# A non-zero `leaks` status or a textual leak finding makes the probe fail, while leaving all
# reports in place for the workflow's unconditional artifact upload.
if [ "$leaks_status" -ne 0 ]; then
    exit "$leaks_status"
fi
if [ -z "$leaks_summary" ]; then
    echo "Apple's leak detector produced no summary" >&2
    exit 1
fi
if grep -Eq '(^|: )[1-9][0-9]* leaks? for ' "$out/leaks.log"; then
    echo "Apple's leak detector found leaked allocations" >&2
    exit 1
fi
