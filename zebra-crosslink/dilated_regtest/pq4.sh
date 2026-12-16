#!/bin/bash
# net4.sh's four-node network, post-quantum (PoC, local branch pq-poc): strict identities
# (`legacy_identities = false`), so each finalizer's identity is the hash of its Bonsai cold key
# and it holds a seat only with a hot-key certificate, and every vote, proposal and certificate
# signature is Bonsai. Each wallet publishes its node's version-0 hot key before the roster
# height; once BFT decides, node 3 rotates to version 1 (2 if version 1's certificate reaches no
# miner, reported as a relay stall) and the run watches it co-sign, switch and keep deciding.
# Builds with release-iter by default.
#
#   dilated_regtest/pq4.sh check   one run in PAYLOAD's mode (default inline); exit 0 on PASS
#   dilated_regtest/pq4.sh all     check once per mode in PAYLOADS (default "inline outlined
#                                  merkle:32768"); exit 0 if every run passed
#   dilated_regtest/pq4.sh up|status|down   as net4.sh, in PAYLOAD's mode
#
# Each mode's run is in $OUT_DIR/pq4-<mode>/ (OUT_DIR defaults to out/; OUT names one run's
# directory outright) and ends with a `measured:` block: real milliseconds per BFT height; per
# node, the BFT application bytes its engine received per second and offered per second (frames,
# bare votes and hellos; outlined bodies and Merkle leaves are offered outside these counts, so
# `received` is the whole), Bonsai signing time; the certificate and size of a block that carries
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
source "$HERE/net4.sh"
FUND=1000000                        # wallet 0 -> wallets 1 and 3, for their certificates' fees
ROTATE=3                            # the node that rotates its hot key
BONSAI_TAG=2; BONSAI_SIG_BYTES=7813 # tag byte included
WATCH=${WATCH:-60}                  # seconds of steady deciding measured before the rotation

# Strict identities, the payload mode, and wallet n allowed the node's control calls, which
# sign its hot-key certificates. The wallet's STP key follows from an identity file it makes
# beside its seed; asking a node that is not there makes the file and prints the key.
node_config() {
  local key m pids=""
  # The wallet waits about 20 s for the absent node, so all four keys are made at once.
  if [ "$2" = 0 ]; then
    for m in $NODES; do
      mkdir -p "$OUT/w$m"
      "$WALLET" --stp "[::ffff:127.0.0.1]:9:-fCmrBqp:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA" \
        --seed-file "$OUT/w$m/wallet.seed" control finalizer-pubkey > "$OUT/w$m/stp_key.txt" 2>/dev/null & pids="$pids $!"
    done
    wait $pids
  fi
  key=$(sed -n 's/^wallet STP client key: //p' "$OUT/w$2/stp_key.txt")
  [ -n "$key" ] || { echo "FAIL: no STP key for wallet$2"; exit 1; }
  printf '\n[stp]\ncontrol_keys = ["%s"]\n' "$key" >> "$1"
  awk -v mode="$PAYLOAD" '{ print }
    /^\[network\.testnet_parameters\.crosslink\]$/ { print "legacy_identities = false" }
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

# Each wallet has its node sign a version-0 hot-key certificate and publishes it; all four must
# be mined by the roster height, or that node has no seat. After the bonds: those must land in
# the staking day's window, and certificates are exempt from it.
after_bonds() {
  settle 0 1000000 || return 1
  for n in 1 2 3 0; do
    # A wallet builds against its own node's tip, which can trail node 0's burst of generated
    # blocks; built too far below it, the action can be refused or expire.
    until t0=$(tip 0); [ "$(tip $n)" -ge $((t0 - 2)) ] \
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
# 44-byte bft_info), then a u16 count and each signer's identity (32) and tagged signature.
block_certificate() {
  local hex p v b sol n i tag len tags="" sizes="" start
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
  n=$(le "${hex:p:4}"); p=$((p + 4))
  for ((i = 0; i < n; i++)); do
    p=$((p + 64)); tag=$((16#${hex:p:2}))
    case $tag in 1) len=65;; 2) len=$BONSAI_SIG_BYTES;; *) echo "$n bad-tag-$tag - 0 0"; return 0;; esac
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

check_pq() {
  trap 'stop_pidfiles; drop_lock; kill ${WATCHDOG:-} 2>/dev/null' EXIT
  ( sleep "${TIMEOUT:-1500}"; kill -TERM $$ ) >/dev/null 2>&1 & WATCHDOG=$!
  trap 'echo "FAILED: timed out after ${TIMEOUT:-1500} s; logs in $OUT"; exit 1' TERM
  say "payload mode $PAYLOAD, strict identities, Bonsai hot keys; out $OUT"
  setup || { echo "FAILED during setup; logs in $OUT"; exit 1; }
  write_env

  #-- Bonsai certificates: every node decides, and each certificate is a quorum of Bonsai signatures
  for n in $NODES; do D0[$n]=$(decided $n); P0[$n]=$(pq_lines $n | wc -l); done
  say "letting the network decide for $WATCH s"; sleep "$WATCH"; sample
  for n in $NODES; do
    [ "$(decided $n)" -gt "${D0[$n]}" ] || fail "node$n decided no TFC in $WATCH s"
    last=$(pq_lines $n | tail -1)
    tags=$(echo "$last" | field sig_tags); sizes=$(echo "$last" | field sig_bytes); signers=$(echo "$last" | field signers)
    say "node$n last decision: height $(echo "$last" | field height), $signers signers, tags $tags, sizes $sizes, section $(echo "$last" | field certificate_bytes) B, signed as v$(echo "$last" | field signed_as_version)"
    [ "${signers:-0}" -ge 3 ] || fail "node$n's last certificate has ${signers:-no} signers"
    [ -n "$tags" ] && [ -z "$(echo "$tags" | tr ',' '\n' | grep -vx "$BONSAI_TAG")" ] || fail "node$n's certificate has tags $tags, not all Bonsai ($BONSAI_TAG)"
    [ -n "$sizes" ] && [ -z "$(echo "$sizes" | tr ',' '\n' | grep -vx "$BONSAI_SIG_BYTES")" ] || fail "node$n's certificate has sizes $sizes, not $BONSAI_SIG_BYTES"
    ID[$n]=$(echo "$last" | field identity)
  done
  # A PoW block whose body carries a certificate, read from its raw bytes on node 2.
  CERT_BLOCK=""; t=$(tip 2)
  for ((h = t; h > ACTIVATION_HEIGHT && h > t - 40; h--)); do
    c=$(block_certificate 2 $h) || continue
    [ "${c%% *}" -gt 0 ] && { CERT_BLOCK="$h $c"; break; }
  done
  if [ -z "$CERT_BLOCK" ]; then fail "no PoW block in the 40 below node2's tip $t carries a certificate"
  else
    set -- $CERT_BLOCK
    say "PoW block $1: $2 signatures, tags $3, sizes $4, certificate section $5 B, block $6 B"
    [ -z "$(echo "$3" | tr ',' '\n' | grep -vx "$BONSAI_TAG")" ] || fail "PoW block $1's certificate has tags $3"
    [ "$5" = $((2 + $2 * (32 + BONSAI_SIG_BYTES))) ] || fail "PoW block $1's certificate section is $5 B, not 2 + $2 x $((32 + BONSAI_SIG_BYTES))"
  fi
  STEADY_FROM=$((P0[0] + 1))

  #-- node ROTATE rotates to hot key v1: it co-signs, then signs with v1 from the roster that names it
  ROT_FROM=$(( $(pq_lines $ROTATE | wc -l) + 1 )); ROT_V=1; STALL=""
  while :; do
    r=$(wtx $ROTATE wallet_staking_action "[{\"PublishHotKey\":{\"key_version\":$ROT_V}}]"); ROT_TX=$(txid_of "$r")
    [ -n "$ROT_TX" ] || fail "node$ROTATE's v$ROT_V certificate: $r"
    say "node$ROTATE publishes hot key v$ROT_V: $ROT_TX"
    # Seconds, not the run's deadline: a certificate that reaches no miner expires in 40 blocks.
    saved=$DEADLINE; DEADLINE=$(( $(date +%s) + 120 )); ROT_H=$(mined 0 "$ROT_TX"); DEADLINE=$saved
    [ "$ROT_H" -gt 0 ] && { say "  mined at $ROT_H"; break; }
    # Seen once in nine rotations: the transaction sat in its own node's mempool until it
    # expired and reached no miner, while the same relay carried every other certificate within
    # seconds. Versions may skip (D5), so the next one is tried once and the stall reported.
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
  [ "$(echo "$first" | field cosignatures)" -gt 0 ] || fail "node$ROTATE made no co-signature before the roster named v$ROT_V"
  verified=0
  for n in $NODES; do
    [ "$n" = "$ROTATE" ] && continue
    c=$(logs $n | grep 'event=bft\.cosignatures_verified ' | tail -1 | field count)
    say "node$n: ${c:-0} co-signatures verified"; verified=$((verified + ${c:-0}))
  done
  [ "$verified" -gt 0 ] || fail "no node verified a co-signature of node$ROTATE's v$ROT_V key"
  # Decisions go on, and node ROTATE's v1 signatures are in them.
  for n in $NODES; do D1[$n]=$(decided $n); done
  say "letting the network decide for 30 s after the switch"; sleep 30; sample
  for n in $NODES; do [ "$(decided $n)" -gt "${D1[$n]}" ] || fail "node$n decided nothing in 30 s after the switch"; done
  after=$(pq_lines 0 | awk -v s="$SWITCH" '{ if (match($0, / height=[0-9]+/) && substr($0, RSTART + 8, RLENGTH - 8) + 0 > s + 1) print }')
  with=$(echo "$after" | grep -c "signer_ids=\"\{0,1\}[^ ]*${ID[$ROTATE]}")
  say "after BFT height $((SWITCH + 1)): $(echo "$after" | grep -c .) certificates decided on node0, $with carrying node$ROTATE's signature"
  [ "$with" -gt 0 ] || fail "no certificate after the switch carries node$ROTATE's v$ROT_V signature"

  #-- agreement and errors
  for n in $NODES; do T[$n]=$(tip $n); F[$n]=$(fin $n); done
  lo=${F[0]}; for n in $NODES; do [ "${F[$n]}" -lt "$lo" ] && lo=${F[$n]}; done
  for n in $NODES; do
    [ $(( T[0] - T[n] )) -le 3 ] && [ $(( T[n] - T[0] )) -le 3 ] || fail "node$n tip ${T[$n]} vs node0 ${T[0]}"
    H[$n]=$(hash_at $n "$lo"); [ "${H[$n]}" = "${H[0]}" ] || fail "node$n has ${H[$n]} at final height $lo, node0 ${H[0]}"
    logs $n | grep -q panicked && fail "node$n panicked"
    ERR[$n]=$(logs $n | grep -c ' level=ERROR ')
    [ "${ERR[$n]}" = 0 ] || { fail "node$n logged ${ERR[$n]} ERROR lines"; logs $n | grep ' level=ERROR ' | cut -c1-240 | sort | uniq -c | sort -rn | head -5; }
  done
  say "agreement: tips ${T[*]}, final heights ${F[*]}, block at $lo ${H[0]:0:16}... on all four"

  #-- measured
  echo "measured ($PAYLOAD):"
  L=$(pq_lines 0 | tail -n +"$STEADY_FROM")
  a=$(echo "$L" | head -1); b=$(echo "$L" | tail -1)
  ha=$(echo "$a" | field height); hb=$(echo "$b" | field height); ta=$(echo "$a" | ts_of); tb=$(echo "$b" | ts_of)
  echo "  BFT heights $ha..$hb on node0: $(echo "$ta $tb $ha $hb" | awk '{ printf "%.0f ms a height over %.0f s", 1000 * ($2 - $1) / ($4 - $3), $2 - $1 }')"
  for n in $NODES; do
    last=$(pq_lines $n | tail -1)
    set -- $(rate $n sent_bytes $STEADY_FROM -1); sent=$1 span=$2
    set -- $(rate $n received_bytes $STEADY_FROM -1); recv=$1
    set -- $(rate $n bare_vote_bytes $STEADY_FROM -1); votes=$1
    set -- $(rate $n hello_bytes $STEADY_FROM -1); hellos=$1
    s=$(echo "$last" | field signatures); us=$(echo "$last" | field signing_us)
    echo "  node$n: received $recv B/s, offered $sent B/s ($votes bare votes, $hellos hellos) over $span s; ${s:-0} signatures, $(( ${us:-0} / (${s:-0} > 0 ? ${s:-0} : 1) )) us each; ${ERR[$n]} ERROR lines"
  done
  [ -n "$CERT_BLOCK" ] && { set -- $CERT_BLOCK; echo "  PoW block $1: $6 B, of which certificate section $5 B ($2 Bonsai signatures)"; }
  echo "  rotation: certificate at PoW $ROT_H, node$ROTATE co-signs from BFT height ${COSIGN_FROM:-?}, signs as v$ROT_V by ${SWITCH:-?} (snapshot PoW ${SNAP_H:-?}), co-signatures verified elsewhere: $verified"
  [ -n "$STALL" ] && echo "  relay stall: $STALL"

  if [ $FAIL = 0 ]; then echo "PASS ($PAYLOAD): Bonsai-signed 4-node net to tip ${T[0]}, final ${F[0]}, rotation of node$ROTATE to v$ROT_V${STALL:+ after a relay stall}, in $(( $(date +%s) - START )) s"
  else echo "FAILED ($PAYLOAD) after $(( $(date +%s) - START )) s; logs in $OUT"; fi
  exit $FAIL
}

case "${1:-check}" in
  check) check_pq;;
  all)
    rc=0
    for p in $PAYLOADS; do PAYLOAD=$p OUT= "$0" check || rc=1; done
    exit $rc;;
  up) up;;
  status) sample;;
  down) stop_pidfiles; drop_lock; echo "down";;
  *) echo "usage: $0 check|all|up|status|down"; exit 2;;
esac
