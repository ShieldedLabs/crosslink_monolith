#!/usr/bin/env bash
# Compile the pinned upstream sizing test alone for two accounting choices.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
mkdir -- "${1:?expected new output directory}"
out=$(realpath "$1")
cd "$here/../../../engine"
sha256sum --quiet -c "$here/../engine.sha256"
sha256sum --quiet -c "$here/inputs.sha256"
src="$PWD/upstream/crates/verifier"
cp "$src/tests/whir_table/search.rs" "$out/"
cd "$out"
cat > counts.rs <<'RS'
extern crate self as verifier;
mod search;
include!("constants.rs");
fn main() {
    for mu in 18..=30 {
        let q = search::levels(mu, 1).into_iter().map(|v| v.queries).collect::<Vec<_>>();
        println!("{mu} {q:?}");
    }
}
RS
grep -Fxq 'pub const QUERY_GRINDING_BITS: u32 = 17;' "$src/src/whir.rs"
grep -Fxq 'pub const SECURITY_BITS: u32 = 128;' "$src/src/transcript.rs"
for bits in 17 0; do
    grep -hE '^pub const (INITIAL_FOLDING_FACTOR|MAX_STACKED_CLAIMS|MAX_STACKED_LOG|RESIDUAL_MAX_LOG|RS_DOMAIN_INITIAL_REDUCTION_FACTOR|RS_DOMAIN_SUBSEQUENT_REDUCTION_FACTOR|SUBSEQUENT_FOLDING_FACTOR|SECURITY_BITS): (usize|u32) = [0-9]+;' \
        "$src/src"/{whir,lib,layout,transcript}.rs > constants.rs
    echo "pub const QUERY_GRINDING_BITS: u32 = $bits;" >> constants.rs
    rustc --edition 2024 -O -A dead_code counts.rs -o "counts$bits"
    "./counts$bits" > "$bits.txt"
done
paste 17.txt 0.txt | awk -F '\t' '{split($1,a," "); split($2,b," "); if (a[1]!=b[1]) exit 1; sub(/^[0-9]+ /,"",$2); print $1" "$2}'
