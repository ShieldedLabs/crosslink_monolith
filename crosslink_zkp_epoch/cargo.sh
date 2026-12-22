#!/usr/bin/env bash
# Runs cargo for this crate with its own toolchain. RUSTFLAGS is taken from ZKP_RUSTFLAGS and is
# otherwise empty, as zebrad's build gives Epoch no target-cpu either: Epoch then asks the CPU for
# PCLMULQDQ at run time. ZKP_RUSTFLAGS="-C target-cpu=native" builds the compile-time path.
export PATH="$HOME/.elan/bin:$HOME/.cargo/bin:$PATH"
export RUSTFLAGS="${ZKP_RUSTFLAGS:-}"
cd "$(dirname "$0")"
exec cargo "$@"
