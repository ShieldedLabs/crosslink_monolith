#!/usr/bin/env bash
# Build both Lean projects from source, regenerate the Rust extraction, and
# check the joint theorem in one fresh kernel environment.
set -euo pipefail
cd "$(dirname "$0")"
v=$PWD
full=()
if [[ ${1:-} == --full ]]; then
    full=(--full)
    shift
elif [[ ${1:-} == --full-fixtures && ${2:-} == /* ]]; then
    full=(--full-fixtures "$2")
    shift 2
fi
if [[ $# == 0 ]]; then
    work=$(mktemp -d)
    trap 'rm -rf -- "$work"' EXIT
elif [[ $# == 2 && $1 == --work-dir && $2 == /* ]]; then
    work=$2
    mkdir -- "$work"
else
    echo 'usage: ./check.sh [--full | --full-fixtures ABSOLUTE_PATH] [--work-dir NEW_ABSOLUTE_PATH]' >&2
    exit 2
fi
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN
ELAN_TOOLCHAIN=$(<../formal/lean-toolchain)
cmp ../formal/lean-toolchain rust/proofs/lean-toolchain
bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH" LAKE_ARTIFACT_CACHE=false
export LEAN_NUM_THREADS=${LEAN_NUM_THREADS:-5}
export RUST_MIN_STACK=${RUST_MIN_STACK:-8388608}
export PYTHONDONTWRITEBYTECODE=1
python3 -m register.capture > "$work/inputs.json"
python3 -m unittest register.test_register
python3 -B inventory/test_inventory.py
python3 -B inventory/test_semantics.py
python3 -B rust/test_extraction.py

../formal/check-agreement.sh --work-dir "$work/formal" | tee "$work/formal.log"
./rust/check.sh --work-dir "$work/rust" | tee "$work/rust.log"

# Both projects import exactly the same statement of the byte predicate.
cmp "$work/formal/PilotDecoded.lean" "$work/rust/PilotDecoded.lean"
mkdir "$work/joint"
cp Admission.lean Replay.lean RunAdmission.lean "$work/joint/"
export LEAN_PATH
LEAN_PATH="$work/joint:$(cat "$work/formal/lean.path"):$(cat "$work/rust/lean.path")"
cd "$work/joint"
"$bin/lean" -t0 -o Admission.olean Admission.lean
"$bin/lean" -t0 -o Replay.olean Replay.lean | tee "$work/joint.log"
"$bin/leanchecker" --fresh -v Replay 2>&1 | tee "$work/replay.log"
grep -Fxq 'replaying Replay with --fresh' "$work/replay.log"
python3 "$v/check_admission.py" --formal "$work/formal" --lean "$bin/lean" \
    --aeneas "$work/joint/RunAdmission.lean" --evidence "$work/admission.tsv" | tee "$work/cases.log"

python3 "$v/check_application.py" --formal "$work/formal" --lean "$bin/lean" --evidence "$work/vote.tsv" "${full[@]}" |
    tee "$work/application.log"

# Inventory the same inputs that the kernel checked. The only intentional
# overlap is PilotDecoded. Review data do not trust pretty-printed types.
read -ra formal <<< "$(sed -n 's/^Audited modules //p' "$work/formal/audit.log")"
read -ra rust <<< "$(sed -n 's/^Audited modules //p' "$work/rust/audit.log")"
mapfile -t modules < <(printf '%s\n' "${formal[@]}" "${rust[@]}" Admission | LC_ALL=C sort -u)
LEAN_ABORT_ON_PANIC=1 "$bin/lean" -t0 --run "$work/formal/DeclarationExport.lean" "${modules[@]}" |
    python3 "$v/inventory/index.py" --include-terms --modules "${modules[@]}" > "$work/inventory.json"
# Full releases also reproduce the entire public signing vector in Lean.
# Build a native executable for this slow known-answer test. Keep its
# generated objects separate from every audited local module.
if (( ${#full[@]} )); then
    (
        unset LEAN_PATH LEAN_SRC_PATH
        mkdir -p "$work/signing/.lake"
        cp "$work/formal/"{*.lean,lean-toolchain,lakefile.toml,lake-manifest.json} "$work/signing/"
        ln -s "$v/../formal/.lake/packages" "$work/signing/.lake/packages"
        cd "$work/signing"
        export LAKE_CACHE_DIR="$work/signing/.lake/cache"
        "$bin/lake" --no-cache build checkSigningVectors > "$work/signing-build.log" 2>&1 ||
            { tail -40 "$work/signing-build.log" >&2; exit 1; }
        .lake/build/bin/checkSigningVectors --full "$v/../blincs/tests/vote.sig"
    ) | tee "$work/signing.log"
fi
cd "$v"
python3 -m register.capture > "$work/complete.json"
cmp "$work/inputs.json" "$work/complete.json"
echo 'Combined fresh replay, admission, raw witnesses and declaration export passed.'
