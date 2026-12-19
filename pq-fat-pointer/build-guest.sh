#!/usr/bin/env bash
set -eu
cd "$(dirname "$0")/guest"
export CARGO_TARGET_RISCV32IM_RISC0_ZKVM_ELF_RUSTFLAGS='-C passes=lower-atomic -C link-arg=-Ttext=0x00200800 -C link-arg=--fatal-warnings -C panic=abort --cfg getrandom_backend="custom"'
cargo +nightly-2026-01-06 build -Z build-std=std,panic_abort -Z build-std-features=compiler-builtins-mem --target riscv32im-risc0-zkvm-elf --release "$@"
