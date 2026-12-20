#!/usr/bin/env bash
# Reproduce the portable BLINCS-128 roster extraction on Linux x86-64.
# Toolchain installation is explicit, local to this crate and checksum-pinned.
set -euo pipefail
cd "$(dirname "$0")"
mode=${1:---check}
case "$mode" in
  --install|--check|--write) ;;
  *) echo "usage: $0 [--install|--check|--write]" >&2; exit 2 ;;
esac
if [[ $# -gt 1 || $(uname -sm) != "Linux x86_64" ]]; then
  echo 'This extraction recipe requires Linux x86-64 and at most one argument.' >&2
  exit 2
fi

tools=${ROSTER_TOOL_HOME:-$PWD/.toolchain}
case "$tools" in /*) ;; *) echo 'ROSTER_TOOL_HOME must be absolute.' >&2; exit 2 ;; esac
nightly="nightly-2026-09-17"
release="nightly-2026.11.09-5a392f4"
archive=54982f0f6bb8ec7080ef9d2a23932aebe6e3c032f32015963bbccc43103f723a
export RUSTUP_HOME="$tools/rustup" RUSTUP_TOOLCHAIN="$nightly"
unset RUSTC RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_TARGET
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT

if [[ "$mode" == --install ]]; then
  mkdir -p "$tools/dist"
  curl --silent --show-error --fail --location --retry 3 -o "$tmp/tools.tgz" \
    "https://github.com/AeneasVerif/aeneas/releases/download/$release/aeneas-linux-x86_64.tar.gz"
  echo "$archive  $tmp/tools.tgz" | sha256sum -c -
  tar xzf "$tmp/tools.tgz" -C "$tools/dist" aeneas charon charon-driver
  rustup toolchain install "$nightly" --profile minimal --no-self-update \
    -c rustc-dev -c rust-src -c llvm-tools
fi

if [[ ! -d "$tools/dist" || ! -d "$RUSTUP_HOME/toolchains" ]]; then
  echo "Run $0 --install to install the pinned tools in $tools" >&2
  exit 1
fi
(cd "$tools/dist" && sha256sum -c - <<'PINS'
66131bcf0e0eb0ba3bbe2ada9feb5253c7051f1cea204a3bdb6f28ffe6cb4306  aeneas
63868b44152a4ee334e99a37b2d45b88aa46316601b2fe142dbaedc6f0492d7a  charon
91419b27887a21991508643a0b612636331e4614558f27febd204643e86f5914  charon-driver
PINS
)
export PATH="$tools/dist:$PATH"
[[ $(charon version) == '0.1.315 (454586e9b770231e66d2062993e632dfc06463e2)' ]]
[[ $(charon toolchain-version) == "$nightly" ]]
[[ $(rustc -vV | awk '/^commit-hash:/ { print $2 }') == 923c95cdf5ba65cea505aa2ea829f578e1506ed8 ]]
[[ $(rustc -vV | awk '/^host:/ { print $2 }') == x86_64-unknown-linux-gnu ]]
charon version
aeneas -version
rustc --version
if [[ "$mode" == --install ]]; then exit 0; fi

# One file, one edition, no dependencies, features, build script or alternate
# crate root. Keep the Rust extraction and Cargo checks on the same target.
python3 - <<'PY'
from pathlib import Path
import tomllib

crate = tomllib.loads(Path("Cargo.toml").read_text())
if (set(crate) != {"package", "lib", "profile"}
        or crate["lib"] != {"name": "rust_roster"}
        or set(crate["package"]) != {"name", "edition", "version", "publish"}
        or crate["package"]["edition"] != "2024"
        or crate["profile"] != {"release": {"overflow-checks": True}}
        or Path("build.rs").exists()
        or list(Path("src").rglob("*.rs")) != [Path("src/lib.rs")]):
    raise SystemExit("Review extraction flags for the changed Rust manifest or source set.")
PY
export CARGO_NET_OFFLINE=true
charon rustc --sysroot default --preset=aeneas --dest-file "$tmp/rust_roster.llbc" -- \
  --crate-type lib --crate-name rust_roster --edition=2024 \
  --target x86_64-unknown-linux-gnu -C overflow-checks=yes src/lib.rs
aeneas -backend lean -dest "$tmp" -namespace RustRoster -loops-to-rec \
  -warnings-as-errors -abort-on-error -no-progress-bar "$tmp/rust_roster.llbc"
if [[ "$mode" == --write ]]; then
  cp "$tmp/RustRoster.lean" proofs/
else
  diff -u proofs/RustRoster.lean "$tmp/RustRoster.lean"
  cargo test --locked --offline --release --all-targets --target-dir "$tmp/target"
  cargo build --locked --offline --release --example roster --target-dir "$PWD/target"
fi
sha256sum src/lib.rs proofs/RustRoster.lean
