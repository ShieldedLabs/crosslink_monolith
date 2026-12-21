#!/usr/bin/env bash
# One stock replay, native proofs, observer comparisons and signed regressions.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
if [[ $# != 2 || $1 != /* || $1 == *:* ]]; then
    echo "usage: bash check.sh NEW_ABSOLUTE_DIRECTORY M3_FIXTURES" >&2
    exit 2
fi
check_inputs() {
    (cd "$here" && sha256sum --quiet -c source.sha256)
    (cd "$here/../../.." && sha256sum --quiet -c "$here/inputs.sha256")
}
check_inputs
fixtures=$(realpath -e "$2")
bash "$here/kernel.sh" "$1"
work=$(realpath "$1")
cmp "$work/audit.log" "$here/declarations.txt"
export CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=6
bash "$here/driver.sh" "$work/driver"
bash "$here/cases.sh" "$work" "$fixtures"
for file in pairs.tsv joins.tsv splits.sha256; do
    cmp "$work/$file" "$here/$file"
done
bash "$here/../public-access/application.sh" "$work" "$fixtures"
check_inputs
