#!/bin/bash
# net4.sh's four-node network, post-quantum (PoC, local branch pq-poc): each finalizer's identity
# is derived from its BLINCS cold key and intent secret, and it holds a seat only with a hot-key certificate, and every vote,
# proposal and certificate signature is a hot-key signature of the binaries' scheme: Ed25519 and
# ML-DSA-44 together, or with HOT_SCHEME=blincs, for binaries built without their default feature
# expensive-signatures, BLINCS. Each wallet publishes its node's version-0 hot key before the roster
# height; once BFT decides, node 3 rotates to version 1 (2 if version 1's certificate reaches no
# miner, reported as a relay stall) and the run watches it co-sign, switch and keep deciding.
# Node 3's rotation goes through the offline cold signer: the node prepares the cold sign request
# over its control channel (`crosslink-wallet control prepare-hot-key`, with an operator's STP key
# of its own), `crosslink-cold-signer sign` signs it from the node's seed, which its cold key
# derives from, the node completes the certificate from the response (`control
# submit-cold-signed`), and wallet 3 publishes it (PublishHotKeyCertificate). The run checks that
# the request the signer showed is the one the node logged. Every v0 certificate goes the wallet's
# way (PublishHotKey: the node prepares, signs with its own cold key, completes).
# Builds with release-iter by default (zebrad, crosslink-cold-signer and crosslink-wallet).
#
#   dilated_regtest/pq4.sh check   one run in PAYLOAD's mode (default inline); exit 0 on PASS,
#                                  1 on FAILED, 3 on STALL (every check passed, but only after
#                                  node 3's v1 certificate stalled in relay and v2 was used, or
#                                  node 3 co-signed and no peer's engine decided a height it
#                                  co-signed at, so none had to verify a co-signature)
#   dilated_regtest/pq4.sh all     check once per mode in PAYLOADS (default "inline outlined
#                                  merkle:32768"); exit 1 if any failed, else 3 if any stalled
#   dilated_regtest/pq4.sh up|status|down   as net4.sh, in PAYLOAD's mode
#
# It checks that every decision each node logs, and every PoW block from activation to the tip,
# carries a quorum of the scheme's signatures; that node 3 co-signs with the new key only once a decided
# BFT block carries the certificate's block, never before; that each peer strips none of node 3's
# co-signatures and refuses no vote or proposal for lacking one, and verifies some if its own
# engine decided a height at which node 3 co-signed; that node 3 signs as the new version from the
# first roster whose snapshot holds its certificate; and that after the switch each node decides 10 heights at no worse than twice its
# own time a height before the rotation, each peer verifying node 3's votes under the new key at
# every height it decides but as many as its worst other voter missed there, plus one.
#
# Each mode's run is in $OUT_DIR/pq4-<mode>/ (OUT_DIR defaults to out/; OUT names one run's
# directory outright) and ends with a `measured:` block: real milliseconds per BFT height; per
# node, the BFT application bytes its engine received per second and offered per second (frames,
# bare votes and hellos; outlined bodies and Merkle leaves are offered outside these counts, so
# `received` is the whole), signing time; the certificate and size of a block that carries
# one; ERROR lines. The time dilation (MULT) speeds the PoW chain only; BFT runs in real time.
# Not covered here: refusing an old key's signatures after the switch (the crosslink scenario
# pair for the snapshot switch does that).
set -u
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd); ROOT=$(cd "$HERE/.." && pwd)
PAYLOAD=${PAYLOAD:-inline}
PAYLOADS=${PAYLOADS:-inline outlined merkle:32768}
OUT_DIR=${OUT_DIR:-$HERE/out}
OUT=${OUT:-$OUT_DIR/pq4-${PAYLOAD//:/-}}
ZEBRAD=${ZEBRAD:-$ROOT/target/release-iter/zebrad}
WALLET=${WALLET:-$ROOT/../crosslink-wallet/target/release-iter/crosslink-wallet}
COLD_SIGNER=${COLD_SIGNER:-$ROOT/target/release-iter/crosslink-cold-signer}
source "$HERE/net4.sh"
FUND=1000000                        # wallet 0 -> wallets 1 and 3, for their certificates' fees
ROTATE=3                            # the node that rotates its hot key
HOT_SCHEME=${HOT_SCHEME:-hybrid}   # the binaries' hot-key scheme, with its tag and tagged signature length
case $HOT_SCHEME in
  blincs) HOT_TAG=4; HOT_SIG_BYTES=6657;;
  hybrid) HOT_TAG=3; HOT_SIG_BYTES=2485;;
  *) echo "HOT_SCHEME is blincs or hybrid"; exit 2;;
esac
WATCH=${WATCH:-60}                  # seconds of steady deciding measured before the rotation

# Strict identities, the payload mode, and wallet n allowed the node's control calls, which
# sign its hot-key certificates; node ROTATE allows its operator's key too (in $OUT/op), which
# prepares and completes its rotation's certificate. A wallet's STP key follows from an identity
# file it makes beside its seed; asking a node that is not there makes the file and prints the key.
node_config() {
  local key m d pids="" keys
  # The wallet waits about 20 s for the absent node, so all five keys are made at once.
  if [ "$2" = 0 ]; then
    rm -rf "$OUT/op"
    for m in $NODES op; do
      d="$OUT/w$m"; [ "$m" = op ] && d="$OUT/op"
      mkdir -p "$d"
      "$WALLET" --stp "[::ffff:127.0.0.1]:9:-fCmrBqp:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA" \
        --seed-file "$d/wallet.seed" control finalizer-pubkey > "$d/stp_key.txt" 2>/dev/null & pids="$pids $!"
    done
    wait $pids
  fi
  key=$(sed -n 's/^wallet STP client key: //p' "$OUT/w$2/stp_key.txt")
  [ -n "$key" ] || { echo "FAIL: no STP key for wallet$2"; exit 1; }
  keys="\"$key\""
  if [ "$2" = "$ROTATE" ]; then
    key=$(sed -n 's/^wallet STP client key: //p' "$OUT/op/stp_key.txt")
    [ -n "$key" ] || { echo "FAIL: no STP key for the operator"; exit 1; }
    keys="$keys, \"$key\""
  fi
  printf '\n[stp]\ncontrol_keys = [%s]\n' "$keys" >> "$1"
  awk -v mode="$PAYLOAD" '{ print }
    /^\[state\]$/ { print "bft_payload_mode = \"" mode "\"" }' "$1" > "$1.new" && mv "$1.new" "$1"
}

# Wallets 1 and 3 get notes to pay their certificates' fees with; wallet 2 already has SEND.
before_staking() {
  for n in 1 3; do
    r=$(wtx 0 wallet_basic_send "[$FUND,\"${UA[$n]}\"]"); t=$(txid_of "$r")
    [ -n "$t" ] || { fail "wallet0 -> wallet$n send: $r"; return 1; }
    say "send $FUND zats wallet0 -> wallet$n: $t"
    settle $n $FUND || return 1
    settle 0 $((4 * BOND + 1000000)) || return 1
  done
}

# Each wallet has its node sign a version-0 hot-key certificate and publishes it once its node's
# tip holds the bonds; all four must be mined by the roster height, or that node has no seat.
# After the bonds: those must land in the staking day's window, and certificates are exempt from it.
after_bonds() {
  settle 0 1000000 || return 1
  for n in 1 2 3 0; do
    # A wallet builds against its own node's tip, which can trail node 0's burst of generated
    # blocks; built too far below it, the action can be refused or expire. A certificate needs an
    # active bond to its identity, so node n's tip must also hold every bond (mined by $staked).
    until t0=$(tip 0); [ "$(tip $n)" -ge $((t0 - 2)) ] && [ "$(tip $n)" -ge "$staked" ] \
          && [ "$(num "$(wrpc $n wallet_spendable_funds | jq -r '.result.tip_height // 0' 2>/dev/null)")" -ge $((t0 - 2)) ]; do
      [ "$(date +%s)" -lt "$DEADLINE" ] || { fail "node$n or wallet$n never caught up with node0 at $t0"; return 1; }
      sleep 1
    done
    r=$(wtx $n wallet_staking_action '[{"PublishHotKey":{"key_version":0}}]'); HK_TX[$n]=$(txid_of "$r")
    [ -n "${HK_TX[$n]}" ] || { fail "node$n's hot-key certificate: $r"; return 1; }
    say "node$n publishes hot key v0: ${HK_TX[$n]}"
  done
  for n in $NODES; do
    h=$(mined 0 "${HK_TX[$n]}"); say "  node$n's certificate mined at $h"
    [ "$h" -gt 0 ] && [ "$h" -le "$ROSTER_HEIGHT" ] || { fail "node$n's certificate mined at $h, not by the roster height $ROSTER_HEIGHT"; return 1; }
  done
}

# Node $1's hot key $2, certified offline, as a finalizer whose cold key is kept away from its
# node does it: the node prepares the request, crosslink-cold-signer signs it from the node's seed
# (its cold key's seed derives from it) with its own salt state, the node completes the
# certificate, and wallet $1 publishes it. Each step's files and output are in $OUT/op/v$2; the
# signer's summary must name the request and hot key the node logged as it prepared it. Echoes the
# wallet's answer, or why a step failed.
publish_offline() {
  local n=$1 v=$2 d="$OUT/op/v$2" logged
  local ctl=("$WALLET" --stp "${STP[$n]}" --seed-file "$OUT/op/wallet.seed" control)
  mkdir -p "$d"
  "${ctl[@]}" prepare-hot-key "$v" "$d/request" > "$d/prepare.out" 2>&1 \
    || { echo "prepare-hot-key: $(tail -1 "$d/prepare.out")"; return 1; }
  "$COLD_SIGNER" sign --node-secret "$OUT/seed$n/state.seed" --salt "$OUT/op/blincs.salt" \
      --request "$d/request" --response "$d/response" --yes > "$d/sign.out" 2>&1 \
    || { echo "crosslink-cold-signer: $(tail -1 "$d/sign.out")"; return 1; }
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    logged=$(logs $n | grep ' event=finalizer\.cold_sign_request ' | grep " key_version=$v " | tail -1)
    [ -n "$logged" ] && break; sleep 1
  done
  [ -n "$logged" ] && grep -q "request *$(echo "$logged" | field request)\$" "$d/sign.out" \
    && grep -q "fingerprint $(echo "$logged" | field hot_key_fingerprint)\$" "$d/sign.out" \
    || { echo "the signer's summary is not the request node$n logged: $(tr '\n' ' ' < "$d/sign.out")"; return 1; }
  "${ctl[@]}" submit-cold-signed "$d/response" "$d/certificate" > "$d/submit.out" 2>&1 \
    || { echo "submit-cold-signed: $(tail -1 "$d/submit.out")"; return 1; }
  wtx $n wallet_staking_action "[{\"PublishHotKeyCertificate\":{\"certificate\":\"$(cat "$d/certificate")\"}}]"
}

#-- reading the logs
# The value of key $1 in each line on stdin; logfmt quotes a value only when it must.
field() { sed -n "s/.* $1=\"\{0,1\}\([^ \"]*\).*/\1/p"; }
pq_lines() { logs "$1" | grep ' event=bft\.pq_stats '; }
# Seconds since the epoch, with milliseconds, of a logfmt line's ts=.
ts_of() { sed -n 's/^ts=\([^ ]*\) .*/\1/p' | while read -r t; do
  s=$(TZ=UTC date -j -f '%Y-%m-%dT%H:%M:%S' "${t%%.*}" +%s 2>/dev/null || date -u -d "${t%%.*}" +%s)
  ms=${t#*.}; echo "$s.${ms%Z}"; done; }
height_of_hash() { num "$(rpc "$1" getblock "[\"$2\",1]" | jq -r '.result.height // 0' 2>/dev/null)"; }

# Prints the certificate section of PoW block $2 on node $1 as "count tags sizes section_bytes
# block_bytes", read from the block's raw bytes: the header (from logical version 5 ending in the
# 44-byte bft_info), then the certificate: the 16-byte signer bitmap, with no length before it, and
# one tagged signature per set bit.
block_certificate() {
  local hex p v b sol n i tag len tags="" sizes="" start bits byte
  hex=$(rpc "$1" getblock "[\"$2\",0]" | jq -r '.result // empty' 2>/dev/null); [ -n "$hex" ] || return 1
  le() { local h=$1 o="" i; for ((i=${#h}-2; i>=0; i-=2)); do o+=${h:i:2}; done; echo $((16#$o)); }
  # The logical version: bit-reversed when any upper bit is set, as Header::logical_version.
  v=$(le "${hex:0:8}")
  if (( v & 0xffff0000 )); then local r=0; for ((i = 0; i < 32; i++)); do r=$(( (r << 1) | ((v >> i) & 1) )); done; v=$r; fi
  p=$(( (4 + 32 + 32 + 32 + 4 + 4 + 32) * 2 ))
  b=$((16#${hex:p:2})); p=$((p + 2))
  if [ "$b" -lt 253 ]; then sol=$b; else sol=$(le "${hex:p:4}"); p=$((p + 4)); fi
  p=$((p + 2 * sol))
  [ "$v" -ge 5 ] || { echo "0 - - 0 $(( ${#hex} / 2 ))"; return 0; }
  p=$((p + 2 * 44)); start=$p
  n=0
  for ((i = 0; i < 16; i++)); do
    byte=$((16#${hex:p:2})); p=$((p + 2))
    while (( byte )); do n=$((n + (byte & 1))); byte=$((byte >> 1)); done
  done
  for ((i = 0; i < n; i++)); do
    tag=$((16#${hex:p:2}))
    case $tag in 1) len=65;; "$HOT_TAG") len=$HOT_SIG_BYTES;; *) echo "$n bad-tag-$tag - 0 0"; return 0;; esac
    tags+="${tags:+,}$tag"; sizes+="${sizes:+,}$len"; p=$((p + 2 * len))
  done
  echo "$n ${tags:--} ${sizes:--} $(( (p - start) / 2 )) $(( ${#hex} / 2 ))"
}

# The rate key $2 of node $1's bft.pq_stats lines grew at, per second, from line $3 to line $4
# (1-based; negative counts from the end), and the seconds between them.
rate() {
  local L a b ta tb va vb
  L=$(pq_lines "$1"); a=$(echo "$L" | sed -n "${3}p"); b=$(echo "$L" | tail -n "${4#-}" | head -1)
  ta=$(echo "$a" | ts_of); tb=$(echo "$b" | ts_of); va=$(echo "$a" | field "$2"); vb=$(echo "$b" | field "$2")
  echo "$va $vb $ta $tb" | awk '{ d = $4 - $3; if (d > 0) printf "%.0f %.1f\n", ($2 - $1) / d, d; else print "0 0" }'
}

# Milliseconds per BFT height over node $1's bft.pq_stats lines $2 to $3 (1-based; $3 negative
# counts from the end), then the first height and the last.
per_height() {
  local L a b
  L=$(pq_lines "$1"); a=$(echo "$L" | sed -n "${2}p")
  if [ "${3#-}" != "$3" ]; then b=$(echo "$L" | tail -n "${3#-}" | head -1); else b=$(echo "$L" | sed -n "${3}p"); fi
  echo "$(echo "$a" | ts_of) $(echo "$b" | ts_of) $(echo "$a" | field height) $(echo "$b" | field height)" \
    | awk '{ if ($4 > $3) printf "%.0f %d %d\n", 1000 * ($2 - $1) / ($4 - $3), $3, $4; else print "0 0 0" }'
}

# Each of node $1's bft.pq_stats lines that breaks the certificate shape: height 0 (the bootstrap's
# genesis) has no signers, and every later certificate a quorum (3 of 4) of signatures of
# HOT_SCHEME's tag and size, its section the 16-byte bitmap and the signatures. Prints one line per fault.
bad_pq_lines() {
  pq_lines "$1" | awk -v tag="$HOT_TAG" -v size="$HOT_SIG_BYTES" '
    function get(key,   m) { if (match($0, " " key "=\"?[^ \"]*")) { m = substr($0, RSTART + length(key) + 2, RLENGTH - length(key) - 2); sub(/^"/, "", m); return m } return "" }
    {
      h = get("height"); n = get("signers") + 0; tags = get("sig_tags"); sizes = get("sig_bytes"); section = get("certificate_bytes") + 0
      if (h == 0) { if (n != 0) print "height 0 has " n " signers"; next }
      bad = ""
      if (n < 3) bad = bad " " n " signers;"
      k = split(tags, t, ","); for (i = 1; i <= k; i++) if (t[i] != tag) { bad = bad " tag " t[i] ";"; break }
      j = split(sizes, z, ","); for (i = 1; i <= j; i++) if (z[i] != size) { bad = bad " size " z[i] ";"; break }
      if (k != n || j != n) bad = bad " " k " tags and " j " sizes for " n " signers;"
      if (section != 16 + n * size) bad = bad " section " section " B;"
      if (bad != "") print "height " h ":" bad
    }'
}

check_pq() {
  [ -x "$COLD_SIGNER" ] || { echo "no crosslink-cold-signer at $COLD_SIGNER"; exit 2; }
  arm_watchdog
  say "payload mode $PAYLOAD, strict identities, $HOT_SCHEME hot keys; out $OUT"
  setup || { echo "FAILED during setup; logs in $OUT"; exit 1; }
  write_env

  #-- steady deciding before the rotation
  for n in $NODES; do D0[$n]=$(decided $n); P0[$n]=$(pq_lines $n | wc -l); STEADY[$n]=$((P0[n] + 1)); done
  say "letting the network decide for $WATCH s"; sleep "$WATCH"; sample
  for n in $NODES; do
    [ "$(decided $n)" -gt "${D0[$n]}" ] || fail "node$n decided no TFC in $WATCH s"
    last=$(pq_lines $n | tail -1); ID[$n]=$(echo "$last" | field identity)
    say "node$n last decision: height $(echo "$last" | field height), $(echo "$last" | field signers) signers, tags $(echo "$last" | field sig_tags), section $(echo "$last" | field certificate_bytes) B, signed as v$(echo "$last" | field signed_as_version)"
  done

  #-- node ROTATE rotates to hot key v1: it co-signs, then signs with v1 from the roster that names it
  for n in $NODES; do
    PRE[$n]=$(pq_lines $n | wc -l)
    set -- $(per_height $n "${STEADY[$n]}" "${PRE[$n]}"); PRE_MS[$n]=$1
    say "node$n before the rotation: ${PRE_MS[$n]} ms a height over BFT heights $2..$3"
    [ "${PRE_MS[$n]}" -gt 0 ] || fail "node$n decided too few heights before the rotation to time them"
  done
  ROT_FROM=$(( PRE[ROTATE] + 1 )); ROT_V=1; STALL=""; UNVERIFIED=""
  while :; do
    r=$(publish_offline $ROTATE $ROT_V); ROT_TX=$(txid_of "$r")
    [ -n "$ROT_TX" ] || fail "node$ROTATE's v$ROT_V certificate: $r"
    say "node$ROTATE publishes hot key v$ROT_V, signed by crosslink-cold-signer: $ROT_TX"
    sed -n 's/^ */  signer: /p' "$OUT/op/v$ROT_V/sign.out" | head -6
    # Seconds, not the run's deadline: a certificate that reaches no miner expires in 40 blocks.
    saved=$DEADLINE; DEADLINE=$(( $(date +%s) + 120 )); ROT_H=$(mined 0 "$ROT_TX"); DEADLINE=$saved
    [ "$ROT_H" -gt 0 ] && { say "  mined at $ROT_H"; break; }
    # Seen once in nine rotations, not root-caused: the transaction sat in its own node's mempool
    # until it expired and reached no miner. Versions may skip (D5), so the next one is tried
    # once, to see the rest of the run, but the run ends as a STALL, not a PASS.
    in_own=$(rpc $ROTATE getrawmempool | jq -r --arg t "$ROT_TX" '.result | index($t) != null' 2>/dev/null)
    in_miner=$(rpc 0 getrawmempool | jq -r --arg t "$ROT_TX" '.result | index($t) != null' 2>/dev/null)
    STALL="v$ROT_V not mined in 120 s (in node$ROTATE's mempool: $in_own, in node0's: $in_miner)"
    say "RELAY STALL: $STALL"
    [ "$ROT_V" = 1 ] || { fail "node$ROTATE's certificates were not mined: $STALL"; break; }
    ROT_V=2
  done
  until pq_lines $ROTATE | tail -n +"$ROT_FROM" | grep -q " signed_as_version=$ROT_V "; do
    [ "$(date +%s)" -lt "$DEADLINE" ] || { fail "node$ROTATE never signed as v$ROT_V"; break; }
    sleep 2
  done
  # The first decision after which node ROTATE had signed as v1. Its engine may already be on
  # the next height when the host logs one, so the roster that named v1 is the one this
  # decision's snapshot made, or the one before.
  first=$(pq_lines $ROTATE | tail -n +"$ROT_FROM" | grep -m1 " signed_as_version=$ROT_V ")
  SWITCH=$(echo "$first" | field height)
  COSIGN_FROM=$(pq_lines $ROTATE | tail -n +"$ROT_FROM" | grep -v ' cosignatures=0 ' | head -1 | field height)
  snapshot_at() { height_of_hash $ROTATE "$(logs $ROTATE | grep " event=bft\.certificate_committed .*height=$1 " | head -1 | field finalized_hash)"; }
  SNAP_H=$(snapshot_at "$SWITCH"); SNAP_PREV=$(snapshot_at $((SWITCH - 2)))
  say "node$ROTATE co-signs from BFT height ${COSIGN_FROM:-?}, signs as v$ROT_V by $SWITCH; snapshots PoW $SNAP_PREV at $((SWITCH - 2)), $SNAP_H at $SWITCH (certificate at $ROT_H); $(echo "$first" | field cosignatures) co-signatures made"
  [ "$SNAP_H" -ge "$ROT_H" ] || fail "node$ROTATE signed as v$ROT_V under a snapshot ($SNAP_H) below the certificate's block ($ROT_H)"
  [ "$SNAP_PREV" -lt "$ROT_H" ] || say "  (the snapshot two heights before the switch already had the certificate: the switch came late)"
  # A node's newest key, which it co-signs with, follows its decided chain: node ROTATE moves to
  # the new version once, when a decided BFT block carries the certificate's block (so its best
  # chain holds it too), and co-signs nothing before. No other node moves (each published v0,
  # which it began with). Signing or mining the certificate moves nothing.
  for n in $NODES; do
    moves=$(logs $n | grep ' event=bft\.hot_key_newest ')
    if [ "$n" != "$ROTATE" ]; then
      [ -z "$moves" ] || fail "node$n's newest hot key moved: $(echo "$moves" | head -1 | field newest)"
      continue
    fi
    say "node$n's newest hot key moves: $(echo "$moves" | grep -c .) ($(echo "$moves" | while read -r m; do printf '%s->%s at PoW %s; ' "$(echo "$m" | field before)" "$(echo "$m" | field newest)" "$(echo "$m" | field tip_height | tr -dc 0-9)"; done))"
    [ "$(echo "$moves" | grep -c .)" = 1 ] && [ "$(echo "$moves" | field newest)" = "$ROT_V" ] \
      || fail "node$n's newest hot key should move once, to v$ROT_V"
    moved_at=$(echo "$moves" | head -1 | field tip_height | tr -dc 0-9)
    [ "${moved_at:-0}" -ge "$ROT_H" ] || fail "node$n made v$ROT_V its newest at PoW ${moved_at:-?}, below the certificate's block $ROT_H"
    # Every decision line before the move: no co-signature made, newest still v0.
    moved_ts=$(echo "$moves" | head -1 | ts_of)
    early=$(pq_lines $n | while read -r l; do
      t=$(echo "$l" | ts_of); awk -v a="$t" -v b="$moved_ts" 'BEGIN { exit !(a < b) }' || break
      echo "$l"; done | grep -v ' cosignatures=0 ' | head -1)
    [ -z "$early" ] || fail "node$n co-signed before its newest hot key moved to the certificate's (BFT height $(echo "$early" | field height))"
  done
  # What proves the co-signatures is each peer verifying them under the published key; a peer
  # strips any it cannot check, and none should be left to strip, nor any vote or proposal refused
  # for lacking one. Node ROTATE co-signs only at heights it votes at between its newest key
  # moving and its roster naming that key, and there may be none: then there is nothing to verify.
  # Those heights are few, and a peer that lags through all of them decides each from a fetched
  # decision rather than its own engine, logs no bft.pq_stats line for it, and may verify none of
  # its votes; so only a peer whose engine decided one of them must have verified a co-signature.
  made=$(pq_lines $ROTATE | tail -1 | field cosignatures); made=${made:-0}
  # The heights at whose decision node ROTATE's count of co-signatures made grew.
  COSIGNED=$(pq_lines $ROTATE | awk '
    function num(key) { return match($0, " " key "=[0-9]+") ? substr($0, RSTART + length(key) + 2, RLENGTH - length(key) - 2) + 0 : -1 }
    { c = num("cosignatures"); if (c > prev) printf "%d ", num("height"); if (c >= 0) prev = c }'); COSIGNED=${COSIGNED% }
  [ "$made" = 0 ] || say "node$ROTATE co-signed at BFT heights ${COSIGNED:-?}"
  verified=0; stripped=0; EXEMPT=""; peers=0; exempt_n=0
  for n in $NODES; do
    [ "$n" = "$ROTATE" ] && continue
    peers=$((peers + 1))
    last=$(pq_lines $n | tail -1)
    c=$(echo "$last" | field cosignatures_verified); s=$(echo "$last" | field cosignatures_stripped)
    rv=$(echo "$last" | field votes_refused); rp=$(echo "$last" | field proposals_refused)
    say "node$n: ${c:-0} co-signatures verified, ${s:-0} stripped, ${rv:-0} votes and ${rp:-0} proposals refused for lacking one"; verified=$((verified + ${c:-0})); stripped=$((stripped + ${s:-0}))
    own=""
    for h in $COSIGNED; do pq_lines $n | grep -q " height=$h " && own+="${own:+ }$h"; done
    if [ "$made" != 0 ] && [ -z "$own" ]; then
      say "  node$n is exempt from verifying one: its engine decided none of BFT heights $COSIGNED (no bft.pq_stats line at them)"
      EXEMPT+="${EXEMPT:+, }node$n"; exempt_n=$((exempt_n + 1))
    fi
    [ "$made" = 0 ] || [ -z "$own" ] || [ "${c:-0}" -gt 0 ] \
      || fail "node$n verified none of node$ROTATE's $made co-signatures with its v$ROT_V key, though its engine decided BFT heights $own, at which node$ROTATE co-signed"
    [ "${s:-0}" = 0 ] || fail "node$n stripped ${s} of node$ROTATE's co-signatures"
    [ "${rv:-0}" = 0 ] && [ "${rp:-0}" = 0 ] || fail "node$n refused ${rv:-0} votes and ${rp:-0} proposals for lacking a co-signature"
  done
  [ "$made" != 0 ] || say "  node$ROTATE made no co-signature (it voted at no height between its newest moving and its roster naming v$ROT_V), so none is required verified"
  # Co-signatures made and every peer exempt: nothing shows one verifying, so the run cannot pass.
  if [ "$made" != 0 ] && [ "$exempt_n" = "$peers" ]; then
    UNVERIFIED="node$ROTATE made $made co-signatures, at BFT heights $COSIGNED, and every peer is exempt from verifying one: no peer's engine decided any of those heights"
    say "UNVERIFIED: $UNVERIFIED"
  fi

  #-- decisions go on at pace after the switch, and node ROTATE's v1 signatures are in them
  for n in $NODES; do
    start=$(pq_lines $n | awk -v s="$SWITCH" '{ if (match($0, / height=[0-9]+/) && substr($0, RSTART + 8, RLENGTH - 8) + 0 > s + 1) { print NR; exit } }')
    limit=$(( $(date +%s) + 60 + 20 * PRE_MS[n] / 1000 ))
    until [ -n "$start" ] && [ "$(pq_lines $n | tail -n +"$start" | wc -l)" -gt 10 ]; do
      [ "$(date +%s)" -lt "$limit" ] && [ "$(date +%s)" -lt "$DEADLINE" ] || break
      sleep 2
      [ -n "$start" ] || start=$(pq_lines $n | awk -v s="$SWITCH" '{ if (match($0, / height=[0-9]+/) && substr($0, RSTART + 8, RLENGTH - 8) + 0 > s + 1) { print NR; exit } }')
    done
    if [ -z "$start" ]; then fail "node$n decided nothing after BFT height $((SWITCH + 1))"; continue; fi
    set -- $(per_height $n "$start" $((start + 10))); post=$1; ha=$2; hb=$3
    if [ $(( hb - ha )) -lt 10 ]; then fail "node$n decided fewer than 10 heights after BFT height $((SWITCH + 1)) in the time allowed"; continue; fi
    say "node$n after the switch: $post ms a height over BFT heights $ha..$hb (before: ${PRE_MS[$n]})"
    [ "$post" -le $(( 2 * PRE_MS[n] )) ] || fail "node$n took $post ms a height after the switch, over twice its ${PRE_MS[$n]} before"
  done
  # Each peer verifies node ROTATE's votes, signed with the new version, at the heights it
  # decides after the switch: verified_voters names whose votes a node verified at the
  # certificate's height. That does not hang on which precommits make the certificate, as its
  # signers do (it keeps the first quorum its decider gathered, 3 of the 4, and in Outlined node
  # 3's is often last for many heights running): node ROTATE's Enter vote, sent to all as it
  # enters the height, is enough. A peer can still decide a height on three precommits before any
  # vote of the fourth voter arrives (about 1 height in 10 per voter on a loaded Mac), so node
  # ROTATE may miss no more heights on a peer than the worst of that peer's other voters, plus
  # one. The certificates' share of node ROTATE is shown, not held.
  for n in $NODES; do
    [ "$n" = "$ROTATE" ] && continue
    after=$(pq_lines $n | awk -v s="$SWITCH" '{ if (match($0, / height=[0-9]+/) && substr($0, RSTART + 8, RLENGTH - 8) + 0 > s + 1) print }')
    total=$(echo "$after" | grep -c .)
    missing=$(echo "$after" | grep -vE "verified_voters=\"?[^ ]*${ID[$ROTATE]}:$ROT_V([,\" ]|$)" | field height | tr '\n' ' ')
    missed=$(echo "$missing" | wc -w | tr -d ' ')
    worst=0; others=""
    for v in $NODES; do
      { [ "$v" = "$ROTATE" ] || [ "$v" = "$n" ]; } && continue
      m=$(echo "$after" | grep -cvE "verified_voters=\"?[^ ]*${ID[$v]}:[0-9]+([,\" ]|$)")
      [ "$m" -gt "$worst" ] && worst=$m
      others+="${others:+, }node$v $m"
    done
    say "node$n verified node$ROTATE's v$ROT_V votes at $((total - missed)) of its $total decided heights after BFT height $((SWITCH + 1)) (missed at: ${missing:-none}; other voters missed: $others)"
    [ "$total" -gt 0 ] || { fail "node$n decided no height after BFT height $((SWITCH + 1))"; continue; }
    [ "$missed" -le $((worst + 1)) ] \
      || fail "node$n has no verified v$ROT_V vote of node$ROTATE at $missed BFT heights ($missing), more than its worst other voter's $worst plus one"
  done
  signed_by() { grep -c "signer_ids=\"\{0,1\}[^ ]*${ID[$ROTATE]}"; }
  before=$(pq_lines 0 | sed -n "${STEADY[0]},${PRE[0]}p")
  after=$(pq_lines 0 | awk -v s="$SWITCH" '{ if (match($0, / height=[0-9]+/) && substr($0, RSTART + 8, RLENGTH - 8) + 0 > s + 1) print }')
  say "certificates on node0 carrying node$ROTATE's signature: $(echo "$before" | signed_by) of $(echo "$before" | grep -c .) before the rotation, $(echo "$after" | signed_by) of $(echo "$after" | grep -c .) after BFT height $((SWITCH + 1))"

  #-- every certificate is a quorum of HOT_SCHEME signatures: each decision on each node, and each PoW block
  for n in $NODES; do
    bad=$(bad_pq_lines $n)
    say "node$n: $(pq_lines $n | wc -l) decisions logged, $(echo "$bad" | grep -c .) off the $HOT_SCHEME shape"
    [ -z "$bad" ] || { fail "node$n decided certificates off the $HOT_SCHEME shape:"; echo "$bad" | head -5; }
  done
  t=$(tip 2); blocks=0; CERT_BLOCK=""
  for ((h = ACTIVATION_HEIGHT + 1; h <= t; h++)); do
    c=$(block_certificate 2 $h) || { fail "PoW block $h: not read from node2"; continue; }
    set -- $c
    [ "$1" -gt 0 ] || continue
    blocks=$((blocks + 1)); CERT_BLOCK="$h $c"
    [ "$1" -ge 3 ] && [ -z "$(echo "$2" | tr ',' '\n' | grep -vx "$HOT_TAG")" ] \
      && [ $(( $4 - $1 * HOT_SIG_BYTES )) -eq 16 ] \
      || fail "PoW block $h's certificate: $1 signatures, tags $2, section $4 B"
  done
  say "PoW blocks $((ACTIVATION_HEIGHT + 1))..$t: $blocks carry a certificate"
  [ "$blocks" -gt 0 ] || fail "no PoW block from $((ACTIVATION_HEIGHT + 1)) to $t carries a certificate"

  #-- agreement and errors
  agreement 3

  #-- measured
  echo "measured ($PAYLOAD):"
  set -- $(per_height 0 "${STEADY[0]}" -1)
  echo "  BFT heights $2..$3 on node0: $1 ms a height"
  for n in $NODES; do
    last=$(pq_lines $n | tail -1)
    set -- $(rate $n sent_bytes "${STEADY[$n]}" -1); sent=$1 span=$2
    set -- $(rate $n received_bytes "${STEADY[$n]}" -1); recv=$1
    set -- $(rate $n bare_vote_bytes "${STEADY[$n]}" -1); votes=$1
    set -- $(rate $n hello_bytes "${STEADY[$n]}" -1); hellos=$1
    s=$(echo "$last" | field signatures); us=$(echo "$last" | field signing_us)
    echo "  node$n: received $recv B/s, offered $sent B/s ($votes bare votes, $hellos hellos) over $span s; ${s:-0} signatures, $(( ${us:-0} / (${s:-0} > 0 ? ${s:-0} : 1) )) us each; ${ERR[$n]} ERROR lines"
  done
  [ -n "$CERT_BLOCK" ] && { set -- $CERT_BLOCK; echo "  PoW block $1: $6 B, of which certificate section $5 B ($2 $HOT_SCHEME signatures)"; }
  echo "  rotation: certificate at PoW $ROT_H, node$ROTATE co-signs from BFT height ${COSIGN_FROM:-?}, signs as v$ROT_V by ${SWITCH:-?} (snapshot PoW ${SNAP_H:-?}), co-signatures made $(pq_lines $ROTATE | tail -1 | field cosignatures), verified elsewhere $verified, stripped elsewhere $stripped${EXEMPT:+, exempt from verifying: $EXEMPT}"
  [ -n "$STALL" ] && echo "  relay stall: $STALL"
  [ -n "$UNVERIFIED" ] && echo "  co-signatures unverified: $UNVERIFIED"

  # Exit 0 on PASS, 1 on FAILED, 3 on STALL: every check passed, but only after a relay stall, or
  # with no peer bound to verify a co-signature node ROTATE made.
  if [ $FAIL != 0 ]; then echo "FAILED ($PAYLOAD) after $(( $(date +%s) - START )) s; logs in $OUT"; exit 1; fi
  if [ -n "$STALL" ] || [ -n "$UNVERIFIED" ]; then
    why="${STALL:+after a relay stall ($STALL)}"
    [ -n "$UNVERIFIED" ] && why+="${why:+, and }with no co-signature shown verified ($UNVERIFIED)"
    echo "STALL ($PAYLOAD): every check passed with node$ROTATE at v$ROT_V, $why; logs in $OUT"; exit 3
  fi
  echo "PASS ($PAYLOAD): $HOT_SCHEME-signed 4-node net to tip ${T[0]}, final ${F[0]}, rotation of node$ROTATE to v$ROT_V, in $(( $(date +%s) - START )) s"
  exit 0
}

case "${1:-check}" in
  check) check_pq;;
  all)
    # Exit 1 if any mode failed, else 3 if any stalled, else 0.
    rc=0; summary=""
    for p in $PAYLOADS; do
      PAYLOAD=$p OUT= "$0" check; r=$?
      case $r in 0) s=PASS;; 3) s=STALL; [ $rc = 0 ] && rc=3;; *) s=FAILED; rc=1;; esac
      summary+="${summary:+, }$p $s"
    done
    echo "pq4 all: $summary"
    exit $rc;;
  up) up;;
  status) sample;;
  down) stop_pidfiles; drop_lock; echo "down";;
  *) echo "usage: $0 check|all|up|status|down"; exit 2;;
esac
