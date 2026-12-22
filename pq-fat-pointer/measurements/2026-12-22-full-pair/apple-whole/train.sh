#!/usr/bin/env bash
# Called by run.sh only after setup and the chosen layout have been applied.
set -euo pipefail
out=$1
cases=$2
label=$3
[[ "$out" == /* && "$cases" == /* && ( "$label" == reference || "$label" == candidate ) ]]
src="$out/source/pq-fat-pointer"
full="$src/verification/recursion/full"
dir="$out/$label-pgo"
script="$full/train-$label.sh"
reader="$out/training-reader"
test -x "$reader"
(cd "$out" && shasum -a 256 -c training-reader.sha256)
export APPLE_LAYOUT_PIN="$out/$label.sha256"
export CARGO_NET_OFFLINE=true RUSTUP_AUTO_INSTALL=0

# Retain the original compiler, training, verification, fixture and active
# source checks. Only replace the setup call, which could disturb the layout.
(cd "$full" && echo '052d7802300b34ad71042747cc45f2559722c4e29cc86a57439c5bedc248bdac  profile-pair.sh' | shasum -a 256 -c -)
awk '
    $0 == "bash setup.sh" {
        ++hits
        print "shasum -a 256 -c \"$APPLE_LAYOUT_PIN\" > \"$out/layout.log\""
        next
    }
    { print }
    END { if (hits != 1) exit 1 }
' "$full/profile-pair.sh" > "$script"
shasum -a 256 "$script"
bash "$script" "$dir" "$cases" "$reader"
(cd "$src/engine" && shasum -a 256 -c "$APPLE_LAYOUT_PIN")
(cd "$dir" && shasum -a 256 -c result.sha256)
(cd "$out" && shasum -a 256 -c training-reader.sha256)
cp "$dir/full_pair" "$out/$label"
