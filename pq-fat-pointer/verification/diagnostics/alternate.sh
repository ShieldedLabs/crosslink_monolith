#!/usr/bin/env bash
# Optional proof experiment. Never update release data from this workspace.
set -euo pipefail
cd "$(dirname "$0")/.."
v=$PWD
if [[ $# != 1 || $1 != /* || $1 == *:* ]]; then
  echo 'usage: bash diagnostics/alternate.sh NEW_ABSOLUTE_DIRECTORY' >&2
  exit 2
fi
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN
ELAN_TOOLCHAIN=$(<../formal/lean-toolchain)
cmp ../formal/lean-toolchain rust/proofs/lean-toolchain
bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH" LAKE_ARTIFACT_CACHE=false PYTHONDONTWRITEBYTECODE=1
export LEAN_NUM_THREADS=${LEAN_NUM_THREADS:-5}
export RUST_MIN_STACK=${RUST_MIN_STACK:-8388608}
python3 -B -m diagnostics.rewrite "$1"
d=$(realpath -- "$1")
work="$d/replay"
mkdir "$work"
"$d/dev/check-agreement.sh" --work-dir "$work/formal" 2>&1 | tee "$work/formal.log"
# Disclosed application checks can run alongside the second library build.
LEAN_PATH="$(cat "$work/formal/lean.path")" python3 -B check_application.py --formal "$work/formal" --lean "$bin/lean" \
    --evidence "$work/vote.tsv" --full > "$work/application.log" &
application=$!
trap 'wait "$application" || true' EXIT
./rust/check.sh --work-dir "$work/rust" 2>&1 | tee "$work/rust.log"
cmp "$work/formal/PilotDecoded.lean" "$work/rust/PilotDecoded.lean"
mkdir "$work/joint"
cp Admission.lean Replay.lean RunAdmission.lean "$work/joint/"
(
    cd "$work/joint"
    export LEAN_PATH
    LEAN_PATH="$work/joint:$(cat "$work/formal/lean.path"):$(cat "$work/rust/lean.path")"
    "$bin/lean" -t0 -o Admission.olean Admission.lean
    "$bin/lean" -t0 -o Replay.olean Replay.lean | tee "$work/joint.log"
    "$bin/leanchecker" --fresh -v Replay 2>&1 | tee "$work/replay.log"
    grep -Fxq 'replaying Replay with --fresh' "$work/replay.log"
    read -ra formal <<< "$(sed -n 's/^Audited modules //p' "$work/formal/audit.log")"
    read -ra rust <<< "$(sed -n 's/^Audited modules //p' "$work/rust/audit.log")"
    mapfile -t modules < <(printf '%s\n' "${formal[@]}" "${rust[@]}" Admission | LC_ALL=C sort -u)
    LEAN_ABORT_ON_PANIC=1 "$bin/lean" -t0 --run "$work/formal/DeclarationExport.lean" "${modules[@]}" |
        python3 -B "$v/inventory/index.py" --include-terms --modules "${modules[@]}" > "$work/inventory.json"
)
trap - EXIT
wait "$application"
cat "$work/application.log"
echo "Alternate build complete. Compare $work with the original replay."
