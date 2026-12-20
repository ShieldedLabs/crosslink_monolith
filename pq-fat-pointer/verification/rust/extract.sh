#!/usr/bin/env bash
# Always resolve source paths relative to this crate.
set -euo pipefail
cd "$(dirname "$0")"
exec python3 -B extract.py "$@"
