#!/usr/bin/env bash
# Runs cargo for this crate with its own toolchain. phargo.bat sets RUSTFLAGS, which would drop
# the target-cpu flag in .cargo/config.toml that Epoch's field arithmetic needs.
export PATH="$HOME/.elan/bin:$HOME/.cargo/bin:$PATH"
unset RUSTFLAGS
cd "$(dirname "$0")"
exec cargo "$@"
