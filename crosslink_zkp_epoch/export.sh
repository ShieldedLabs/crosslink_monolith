#!/usr/bin/env bash
# Builds the Lean exporter and writes circuits/quorum.iwk. Needs prepare.sh to have run once.
set -euo pipefail
export PATH="$HOME/.elan/bin:$HOME/.cargo/bin:$PATH"
cd "$(dirname "$0")/lean"
mkdir -p ../circuits
lake build export_quorum
.lake/build/bin/export_quorum ../circuits/quorum.iwk
ls -l ../circuits/quorum.iwk
