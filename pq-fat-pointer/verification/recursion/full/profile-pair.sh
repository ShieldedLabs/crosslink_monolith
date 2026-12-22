#!/usr/bin/env bash
# Train on different ordered statements from the timed h10,h11 pair.
set -euo pipefail
if [[ "$#" != 3 || "$1" != /* || "$1" == *:* || "$1" == *' '* ]];then
    echo "usage: bash profile-pair.sh NEW_ABSOLUTE_DIR V5_FIXTURES REFERENCE_FULL_PAIR" >&2
    exit 2
fi
here=$(cd "$(dirname "$0")" && pwd -P)
root=$(cd "$here/../../.." && pwd -P)
cases=$(realpath "$2")
control=$(realpath "$3")
test -x "$control"
mkdir "$1"
out=$(cd "$1" && pwd -P)
awk '$2 == "s8-sparse.full" { found++; print } END { if (found != 1) exit 1 }' \
    "$here/parents.sha256" > "$out/parent.sha256"
for stem in h11 h10 s8 sparse; do
    for suffix in v5 public; do
        awk -v path="$stem.$suffix" '$2 == path { found++; print } END { if (found != 1) exit 1 }' \
            "$root/verification/compact/v5/cases/certificates.sha256"
    done
done > "$out/training.sha256"
(cd "$cases" && shasum -a 256 -c "$out/training.sha256" > "$out/fixture.log")
cd "$root/engine"
bash setup.sh
(cd upstream && shasum -a 256 -c "$here/../upstream-active.sha256" > "$out/engine.log")
rustc -Vv | tee "$out/compiler.txt"
target=$(awk '/^host:/{print $2}' "$out/compiler.txt")
case "$target" in
    aarch64-apple-darwin) cpu=apple-m1; threads=6; limit=0 ;;
    x86_64-unknown-linux-gnu) cpu=native; threads=12; limit=8388608 ;;
    *) echo "Use Intel Linux or Apple Silicon for this benchmark recipe." >&2;exit 1 ;;
esac
profdata="$(rustc --print sysroot)/lib/rustlib/$target/bin/llvm-profdata"
if [[ ! -x "$profdata" ]];then
    echo "Install matching llvm-tools-preview with rustup." >&2
    exit 1
fi
"$profdata" --version >> "$out/compiler.txt"
mkdir "$out/raw" "$out/training"
export CARGO_TARGET_DIR="$out/target"
unset CARGO_ENCODED_RUSTFLAGS LLVM_PROFILE_FILE RUSTFLAGS
unset CROSSLINK_NO_SME CROSSLINK_SME_TRACE CROSSLINK_GPU_TRACE CROSSLINK_STAGE_RUSAGE
unset CARGO_PROFILE_RELEASE_LTO CARGO_PROFILE_RELEASE_CODEGEN_UNITS
unset CROSSLINK_SME_OWNER CROSSLINK_SME_HASH _RJEM_MALLOC_CONF
export RUST_MIN_STACK=8388608
build() {
    RUSTFLAGS="-Ctarget-cpu=$cpu $1" cargo build --release --locked --target "$target" --example full_pair
    cp "$CARGO_TARGET_DIR/$target/release/examples/full_pair" "$out/$2"
}
build "-Cprofile-generate=$out/raw" training/model
(
    cd "$out/training"
    export RAYON_NUM_THREADS="$threads" CROSSLINK_POOL_THREADS="$threads" CROSSLINK_LOW_MEMORY=0 CROSSLINK_NO_GPU=1
    if ((limit)); then
        ulimit -v "$limit"
        export _RJEM_MALLOC_CONF=retain:false,narenas:4
    fi
    ulimit -c 0
    for pair in 'h11 h10' 'h10 h10' 'h11 h11' 's8 sparse'; do
        read -r a b <<< "$pair"
        cp "$cases/$a.public" .
        cp "$cases/$b.public" .
        ./model prove "$a.public" "$b.public" "$cases/$a.v5" "$cases/$b.v5" "$a-$b.full"
        "$control" verify "$a.public" "$b.public" "$a-$b.full"
        ./model verify "$a.public" "$b.public" "$a-$b.full"
    done
    shasum -a 256 -c "$out/parent.sha256"
) > "$out/training.log" 2>&1
"$profdata" merge -o "$out/profile.profdata" "$out/raw"
test -s "$out/profile.profdata"
build "-Cprofile-use=$out/profile.profdata" full_pair
(cd "$out" && shasum -a 256 profile.profdata full_pair | tee result.sha256)
