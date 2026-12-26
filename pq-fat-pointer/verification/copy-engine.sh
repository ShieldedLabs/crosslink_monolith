#!/usr/bin/env bash
# Copy working source files selected by Git, including new unignored files.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd -P)
dest=$(cd "$1" && pwd -P)
cd "$root"
git ls-files -z --cached --others --exclude-standard -- \
    engine blincs native-blake3 statement formal |
    while IFS= read -r -d '' file; do
        if [[ -f "$file" || -L "$file" ]]; then
            printf '%s\0' "$file"
        fi
    done |
    tar -cf - --null -T - | tar -xf - -C "$dest"
