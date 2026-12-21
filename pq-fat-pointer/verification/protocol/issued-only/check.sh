#!/usr/bin/env bash
# One fresh official replay plus native, comparator and signed application tests.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
if [[ $# -lt 1 || $# -gt 2 || $1 != /* || $1 == *:* ]]; then
    echo "usage: bash check.sh NEW_ABSOLUTE_DIRECTORY [M3_FIXTURES]" >&2
    exit 2
fi
check_inputs() {
    (cd "$here" && sha256sum --quiet -c source.sha256)
    (cd "$here/../../.." && sha256sum --quiet -c "$here/inputs.sha256")
}
check_inputs
bash "$here/kernel.sh" "$1"
work=$(realpath "$1")
cmp "$work/audit.log" "$here/declarations.txt"
if [[ $# == 2 ]]; then
    fixtures=$(realpath -e "$2")
    bash "$here/native.sh" "$work/native" "$fixtures"
else
    bash "$here/native.sh" "$work/native"
    fixtures="$work/native"
fi
bash "$here/cases.sh" "$work" "$fixtures"
cmp "$work/cases.tsv" "$here/cases.tsv"
cmp "$work/inbox.tsv" "$here/inbox.tsv"
bash "$here/../public-access/application.sh" "$work" "$fixtures"
check_inputs
