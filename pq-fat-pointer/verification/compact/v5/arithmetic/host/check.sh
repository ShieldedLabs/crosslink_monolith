#!/usr/bin/env bash
set -euo pipefail
src=$(dirname "$(realpath "$0")")
engine=$(realpath "$1")
mkdir -- "$2"
cd "$2"
mkdir src
cp "$engine/upstream/crates/verifier/src/field.rs" field.rs
cp "$engine/host-clmul/src/lib.rs" host_clmul.rs
sha256sum -c <<'END'
bb8c840cf2df91a749200678ebbcc495dc735fb4bac64be4176fd00cadb3cae6  field.rs
5bd412e58dd36941705c3d429237846a927d1176c555d294ba520c75d397e574  host_clmul.rs
END
cp "$src"/{lib.rs,Cargo.toml} .
cp lib.rs field.rs host_clmul.rs src/
cp -R "$src"/{RustHost,RustApple} .
export LEAN_PATH="$PWD:$LEAN_PATH"
export CARGO_HOME="$PWD/cache" CARGO_TARGET_DIR="$PWD/target"
mkdir -p cache
srcroot="$(rustc --print sysroot)/lib/rustlib/src/rust/library"
cat >cache/config.toml <<TOML
[source.crates-io]
replace-with = "local"
[source.local]
directory = "$srcroot/vendor"
TOML
RUSTFLAGS="-C target-cpu=apple-m1" cargo check --offline -Zbuild-std=std --target aarch64-apple-darwin
lib=sysroot/lib/rustlib/aarch64-apple-darwin/lib
mkdir -p "$lib"
find "$PWD/target/aarch64-apple-darwin/debug/build" \( -name '*.rlib' -o -name '*.rmeta' \) -exec ln -s -t "$lib" {} +
extract() {
  local crate=$1 model=$2 sys=$3 target=$4 cpu=$5 input=$6
  mkdir "$crate"
  charon rustc --sysroot "$sys" --preset=aeneas --start-from crate::mul --dest-file "$crate.llbc" -- \
    --crate-type lib --crate-name "$crate" --edition 2024 --target "$target" -C "$cpu" \
    --cfg 'feature="host-clmul"' -C opt-level=3 -C overflow-checks=yes "$input"
  aeneas -backend lean -split-files -namespace "$model" -loops-to-rec -warnings-as-errors \
    -abort-on-error -no-progress-bar -dest "$crate" "$crate.llbc"
  for file in Funs Types; do cmp "$crate/$file.lean" "$model/$file.lean"; done
  for f in TypesExternal Types FunsExternal Funs Bridge; do
    if [[ -e "$model/$f.lean" ]]; then
      lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "$model/$f.olean" "$model/$f.lean"
    fi
  done
}
extract rust_host RustHost default x86_64-unknown-linux-gnu target-feature=+pclmulqdq lib.rs
extract rust_apple RustApple "$PWD/sysroot" aarch64-apple-darwin target-cpu=apple-m1 src/lib.rs
lean -t0 -o RustHost/Audit.olean RustHost/Audit.lean
leanchecker -v RustHost RustApple
leanchecker --fresh -v RustHost.Audit
