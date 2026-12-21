#!/usr/bin/env bash
# Start with no local build outputs. By default only the sixteen public files
# are needed. The separate --with-batches regression requires full M3 fixtures.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
batches=no
if [[ ${1:-} == --with-batches ]]; then
    batches=yes
    shift
fi
if [[ $# != 2 || $1 != /* || $1 == *:* ]]; then
    echo "usage: bash check.sh [--with-batches] NEW_ABSOLUTE_DIRECTORY M3_FIXTURE_DIRECTORY" >&2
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
bash "$here/views.sh" "$work" "$fixtures"
cmp "$work/events.tsv" "$here/events.tsv"
if [[ $batches == yes ]]; then
    bash "$here/application.sh" "$work" "$fixtures"
fi
check_inputs
