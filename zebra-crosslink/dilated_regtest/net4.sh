#!/bin/bash
# Time-dilated four-node local Crosslink network: four zebrads peered with each other, nodes 0
# and 1 running the internal miner, one headless crosslink-wallet per node linked to it over STP
# (wallet 0 holds the built-in faucet), and a bond from wallet 0 to each node's finalizer placed
# before the bootstrap roster height, so all four finalize once BFT activates at height 1451.
# Needs a built zebrad (cargo build -p zebrad), a built crosslink-wallet (cargo build --bin
# crosslink-wallet in crosslink-wallet/), curl and jq. macOS and Linux.
#
#   dilated_regtest/net4.sh check    build the network, assert, stop it (exit 0 on PASS)
#   dilated_regtest/net4.sh up       build the network, past BFT activation, and leave it running
#   dilated_regtest/net4.sh status   tips, final heights and decisions of a running network
#   dilated_regtest/net4.sh down     stop a network `up` left running
#
# Ports, node n = 0..3: node JSON-RPC 9232+10n, P2P 9233+10n, lightwalletd gRPC (TLS) 19234+10n,
# STP 19235+10n, wallet n's JSON-RPC 9290+n. `up` prints each node's STP address and writes them
# with the ports to out/net4/net4.env; node n's log is out/net4/node<n>.log, wallet n's
# out/net4/wallet<n>.log.
#
# check and up take /tmp/xl-regtest.lock, which the regtests on this machine share; up keeps it
# until down. NET4_LOCK=0 skips it. TIMEOUT (default 900 s) bounds check and the setup of up.
#
# Another script can source this one to build the same network with changes (pq4.sh does): OUT,
# ZEBRAD and WALLET may be set first, setup, arm_watchdog and agreement are there to call, and
# these functions, when defined, are called:
#   node_config <toml> <n>   after node n's config is rendered, to edit it
#   before_staking           in setup, once wallet 2 is paid, before mining to the staking height
#   after_bonds              in setup, once the four bonds are mined
set -u
MODE=${1:-check}
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd); ROOT=$(cd "$HERE/.." && pwd); OUT=${OUT:-$HERE/out/net4}
ZEBRAD=${ZEBRAD:-$ROOT/target/debug/zebrad}
WALLET=${WALLET:-$ROOT/../crosslink-wallet/target/debug/crosslink-wallet}
LOCK=/tmp/xl-regtest.lock
N=4; NODES="0 1 2 3"
MULT=${MULT:-20}                    # time dilation: chain seconds per real second
BOND=10000000                       # 0.1 cTAZ, a power of ten as bonds must be
SEND=5000000                        # wallet 0 -> wallet 2, before activation
SEND2=1000000                       # wallet 0 -> wallet 3, after activation
FUNDING_HEIGHT=150; STAKING_HEIGHT=300; ROSTER_HEIGHT=450; ACTIVATION_HEIGHT=1451
SEEDS=("This is node one." "This is node two." "This is node three." "This is node four.")
# Each node's peer key follows from its seed string alone (zebra-state new_network.rs).
KEYS=(a_X7fW19cD-SRcKvYO6032rXALdcLx7LHvdp0CByW7I n3wA8tTe6ZQ0DUDUR1l6pfNCo3Qhl0HtpuuS4v3Ct_I
      HM4WRlvHEgeA88K_Db0Fnxh4gHvhWAh2XZH9c1r2YEo 3kw9W5V9bTg1Qt2CgAYKc4C4ic0OVcamD1VUZx_5q10)
MINE=(true true false false)
MINER=(tmF1xjfhsSzhy55dmhorzTnKjtHhZmPKzts tmPFQuXDRqVx5H3nqTBWrh7Vj5UP4pCV5NJ
       tmPFQuXDRqVx5H3nqTBWrh7Vj5UP4pCV5NJ tmPFQuXDRqVx5H3nqTBWrh7Vj5UP4pCV5NJ)
rpc_port() { echo $((9232 + 10 * $1)); }
p2p_port() { echo $((9233 + 10 * $1)); }
wallet_port() { echo $((9290 + $1)); }
FAIL=0

# Calls are bounded by the deadline once one is set, else by 30 s.
left() { if [ -n "${DEADLINE:-}" ]; then echo $(( DEADLINE - $(date +%s) + 1 )); else echo 30; fi; }
rpc() { curl -s -m "$(left)" -X POST "http://127.0.0.1:$(rpc_port "$1")" -H 'content-type: application/json' -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"$2\",\"params\":${3:-[]}}"; }
wrpc() { curl -s -m "$(left)" -X POST "http://127.0.0.1:$(wallet_port "$1")" -H 'content-type: application/json' -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"$2\",\"params\":${3:-[]}}"; }
num() { case "$1" in ''|*[!0-9]*) echo 0;; *) echo "$1";; esac; }
tip() { num "$(rpc "$1" getblockchaininfo | jq -r '.result.blocks // 0' 2>/dev/null)"; }
fin() { num "$(rpc "$1" get_tfl_final_block_height_and_hash | jq -r '.result.height // 0' 2>/dev/null)"; }
hash_at() { rpc "$1" getblockhash "[$2]" | jq -r '.result // "-"' 2>/dev/null; }
spendable() { num "$(wrpc "$1" wallet_spendable_funds | jq -r '.result.spendable_zats // 0' 2>/dev/null)"; }
funds() { wrpc "$1" wallet_spendable_funds | jq -c '.result|del(.tip_height)' 2>/dev/null; }
# The height a node has the transaction at, 0 while it is unmined or unknown.
tx_height() { num "$(rpc "$1" getrawtransaction "[\"$2\",1]" | jq -r '.result.height // 0' 2>/dev/null)"; }
logs() { cat "$OUT"/node$1.log* "$OUT"/node$1.err* 2>/dev/null; }
decided() { logs "$1" | grep -c 'event=bft\.certificate_committed '; }
say() { echo "$(date +%T) $*"; }
fail() { echo "FAIL: $*"; FAIL=1; }
sample() {
  for n in $NODES; do say "node$n tip=$(tip $n) fin=$(fin $n) decided=$(decided $n) errors=$(logs $n | grep -c ' level=ERROR ')"; done
}

stop_pidfiles() {
  # Wallets first, so they do not log a dead node's refused connections.
  for f in "$OUT"/wallet*.pid "$OUT"/node*.pid; do
    [ -f "$f" ] || continue
    p=$(cat "$f"); kill "$p" 2>/dev/null
    for _ in 1 2 3 4 5 6 7 8 9 10; do kill -0 "$p" 2>/dev/null || break; sleep 1; done
    kill -9 "$p" 2>/dev/null; rm -f "$f"
  done
}
take_lock() {
  [ "${NET4_LOCK:-1}" = 0 ] && return 0
  until mkdir "$LOCK" 2>/dev/null; do echo "waiting for $LOCK"; sleep 10; done
  touch "$OUT/.holds-lock"
}
drop_lock() { [ -f "$OUT/.holds-lock" ] && { rm -f "$OUT/.holds-lock"; rmdir "$LOCK" 2>/dev/null; }; return 0; }

# Runs a command in a session of its own, so `up` leaves it running after the shell that started
# it, and its whole process group, are gone (nohup alone does not survive a killed group).
detach() {
  if command -v setsid >/dev/null; then exec setsid "$@"; fi
  exec perl -MPOSIX=setsid -e 'setsid(); exec @ARGV or die "exec $ARGV[0]: $!"' "$@"
}
start_node() {
  n=$1; peers=""
  for m in $NODES; do
    [ "$m" = "$n" ] && continue
    peers="$peers${peers:+, }\"[::ffff:127.0.0.1]:$((13001 + m)):ibsdmsFQ:${KEYS[$m]}\""
  done
  sed "s|@OUT@|$OUT|g; s|@N@|$n|g; s|@START@|$START|g; s|@MULT@|$MULT|; s|@MINE@|${MINE[$n]}|; s|@MINER@|${MINER[$n]}|;
       s|@P2P@|$(p2p_port $n)|; s|@RPC@|$(rpc_port $n)|; s|@BFT@|$((13301 + n))|; s|@NET@|$((13001 + n))|;
       s|@SEED@|${SEEDS[$n]}|; s|@PEERS@|$peers|" "$HERE/net4.toml.in" > "$OUT/node$n.toml"
  hook node_config "$OUT/node$n.toml" "$n"
  # detach execs, so the recorded pid is the node itself.
  (cd "$ROOT" && detach "$ZEBRAD" -c "$OUT/node$n.toml" start > "$OUT/node$n.log" 2> "$OUT/node$n.err" < /dev/null) &
  echo $! > "$OUT/node$n.pid"; disown $!
}
node_stp() { logs "$1" | grep -o 'Crosslink STP address: [^ "]*' | head -1 | cut -d' ' -f4; }
start_wallet() {
  n=$1; mkdir -p "$OUT/w$n"; faucet=""; [ "$n" = 0 ] && faucet=--faucet
  (detach "$WALLET" --headless --stp "${STP[$n]}" $faucet --rpc-listen "127.0.0.1:$(wallet_port $n)" \
    --seed-file "$OUT/w$n/wallet.seed" > "$OUT/wallet$n.log" 2> "$OUT/wallet$n.err" < /dev/null) &
  echo $! > "$OUT/wallet$n.pid"; disown $!
}

# Calls function $1, if a sourcing script defined it, with the rest as its arguments.
hook() { if [ "$(type -t "$1")" = function ]; then "$@"; fi; }

# Waits until wallet $1 can spend $2 zats. The internal miners move the chain meanwhile; no
# generate calls here, since a wallet building a transaction must stay inside its expiry window.
settle() {
  until [ "$(spendable "$1")" -ge "$2" ]; do
    [ "$(date +%s)" -lt "$DEADLINE" ] || { fail "wallet$1 never reached $2 spendable zats"; return 1; }
    sleep 1
  done
}
# Waits until node $1 has tx $2 in a block and echoes the height.
mined() {
  until h=$(tx_height "$1" "$2") && [ "$h" -gt 0 ]; do
    [ "$(date +%s)" -lt "$DEADLINE" ] || break
    sleep 1
  done
  echo "$h"
}
# A wallet RPC that builds a transaction, with its duration and the chain it ran across.
wtx() {
  local t0 h0 r; t0=$(date +%s); h0=$(tip 0)
  r=$(wrpc "$@")
  say "  $2 took $(( $(date +%s) - t0 )) s, node0 tip $h0 -> $(tip 0)" >&2
  echo "$r"
}
# Mines on node 0 up to height $1, a block at a time and paced: a node 1 whose own mined fork
# falls ~100 blocks behind a burst of node 0's never rejoins the network.
mine_to() { while [ "$(tip 0)" -lt "$1" ] && [ "$(date +%s)" -lt "$DEADLINE" ]; do rpc 0 generate '[1]' >/dev/null; sleep 0.2; done; }
# Returns a txid the wallet answers with, or fails with its error.
txid_of() { echo "$1" | jq -r '.result.txid // empty' 2>/dev/null; }

setup() {
  TIMEOUT=${TIMEOUT:-1500}; DEADLINE=$(( $(date +%s) + TIMEOUT ))
  [ -x "$ZEBRAD" ] || { echo "no zebrad at $ZEBRAD"; exit 2; }
  [ -x "$WALLET" ] || { echo "no crosslink-wallet at $WALLET"; exit 2; }
  ls "$OUT"/*.pid >/dev/null 2>&1 && { echo "a network is already up in $OUT; run: $0 down"; exit 2; }
  mkdir -p "$OUT"
  take_lock
  rm -rf "$OUT"/state? "$OUT"/state?.seed "$OUT"/seed? "$OUT"/tenderlink* "$OUT"/w? "$OUT"/*.log* "$OUT"/*.err* "$OUT"/net4.env
  for n in $NODES; do mkdir -p "$OUT/seed$n"; done   # the signing image lives beside each seed
  START=$(date +%s)
  for n in $NODES; do start_node $n; done
  for n in $NODES; do
    until FIN[$n]=$(logs $n | sed -n 's/.* event=finalizer\.address .* address=\(zfin[a-z]*1[02-9ac-hj-np-z]*\).*/\1/p' | head -1) && [ -n "${FIN[$n]}" ] \
          && STP[$n]=$(node_stp $n) && [ -n "${STP[$n]}" ]; do
      logs $n | grep -q 'shutting down Zebra due to an error' && { echo "FAIL: node$n did not start; see $OUT/node$n.err"; exit 1; }
      [ "$(date +%s)" -lt "$DEADLINE" ] || { echo "FAIL: node$n printed no STP address"; exit 1; }
      sleep 1
    done
    say "node$n rpc=$(rpc_port $n) stp=${STP[$n]} finalizer=${FIN[$n]:0:24}..."
  done
  for n in $NODES; do start_wallet $n; done
  for n in $NODES; do
    until UA[$n]=$(wrpc $n wallet_spendable_funds | jq -r '.result.address // empty' 2>/dev/null) && [ -n "${UA[$n]}" ]; do
      kill -0 "$(cat "$OUT/wallet$n.pid")" 2>/dev/null || { echo "FAIL: wallet$n exited; see $OUT/wallet$n.err"; exit 1; }
      [ "$(date +%s)" -lt "$DEADLINE" ] || { echo "FAIL: wallet$n never synced; see $OUT/wallet$n.err"; exit 1; }
      sleep 2
    done
    say "wallet$n rpc=127.0.0.1:$(wallet_port $n) on node$n, address ${UA[$n]:0:24}..."
  done

  #-- faucet -> wallet 0, wallet 0 -> wallet 2, then four bonds from wallet 0
  # By the Crosslink activation height enough coinbase is mature, and no payment straddles the upgrade.
  mine_to "$FUNDING_HEIGHT"
  say "faucet -> wallet0: $(wrpc 0 requestfaucetdonation "[{\"address\":\"${UA[0]}\"}]" | jq -c '.result // .error')"
  settle 0 $((4 * BOND + SEND + 1000000)) || return 1
  # The donation reply has no txid; the wallet logs each faucet transaction it sends, and the
  # last one sent is the one that paid (an earlier one can expire on a fast chain).
  FAUCET_TX=$(grep -o 'faucet: sent tx [0-9a-f]*' "$OUT/wallet0.log" | tail -1 | cut -d' ' -f4)
  say "faucet tx: ${FAUCET_TX:-not logged}"
  r=$(wtx 0 wallet_basic_send "[$SEND,\"${UA[2]}\"]"); SEND_TX=$(txid_of "$r")
  [ -n "$SEND_TX" ] || { fail "wallet0 -> wallet2 send: $r"; return 1; }
  say "send $SEND zats wallet0 -> wallet2: $SEND_TX"
  settle 2 $SEND || return 1
  settle 0 $((4 * BOND + 1000000)) || return 1
  hook before_staking || return 1
  mine_to "$STAKING_HEIGHT"
  for n in $NODES; do
    cmd=$(jq -cn --arg f "${FIN[$n]}" --argjson a "$BOND" '{Create:{amount_zats:$a,target_finalizer:$f}}')
    r=$(wtx 0 wallet_staking_action "[$cmd]"); BOND_TX[$n]=$(txid_of "$r")
    [ -n "${BOND_TX[$n]}" ] || { fail "bond -> node$n: $r"; return 1; }
    say "bond $BOND zats wallet0 -> node$n's finalizer: ${BOND_TX[$n]}"
    h=$(mined 0 "${BOND_TX[$n]}"); say "  mined at $h"
    [ "$n" = 3 ] || settle 0 $(( (3 - n) * BOND + 1000000 )) || return 1
  done
  staked=$(tip 0)
  [ "$staked" -lt "$ROSTER_HEIGHT" ] || fail "bonds landed at height $staked, at or past the roster height $ROSTER_HEIGHT"
  hook after_bonds || return 1
  say "positions: $(wrpc 0 wallet_staking_positions | jq -c '.result.active | map_values(length)')"

  #-- on past activation until BFT has finalized something
  mine_to $((ACTIVATION_HEIGHT + 20))
  ACTIVATED_AT=$(date +%s)
  until [ "$(fin 0)" -gt "$ACTIVATION_HEIGHT" ]; do
    [ "$(date +%s)" -lt "$DEADLINE" ] || { fail "node0 finalized nothing past the activation height"; return 1; }
    rpc 0 generate '[1]' >/dev/null; sleep 1
  done
  sample
  # A node's block downloads can stall for a minute or two, leaving it on its own fork or far
  # behind (zebra-state new_network.rs, `downloads=42` pinned in its sync profile); allow that
  # to heal, and fail on a node still apart after 120 s.
  t0=$(date +%s)
  for n in $NODES; do
    while d=$(( $(tip 0) - $(tip $n) )); [ "$d" -gt 5 ] || [ "$d" -lt -5 ]; do
      [ $(( $(date +%s) - t0 )) -lt 120 ] || { fail "node$n is $d blocks off node0's tip after 120 s: split from the network"; break; }
      [ "${said[$n]:-}" ] || { say "node$n is $d blocks off node0's tip; waiting for it"; said[$n]=1; }
      sleep 2
    done
  done
  [ $(( $(date +%s) - t0 )) -lt 3 ] || { say "all nodes together after $(( $(date +%s) - t0 )) s"; sample; }
}

write_env() {
  {
    for n in $NODES; do
      echo "NODE${n}_RPC=127.0.0.1:$(rpc_port $n)"
      echo "NODE${n}_GRPC=https://127.0.0.1:$((19234 + 10 * n))"
      echo "NODE${n}_STP=${STP[$n]}"
      echo "NODE${n}_FINALIZER=${FIN[$n]}"
      echo "WALLET${n}_RPC=127.0.0.1:$(wallet_port $n)"
      echo "WALLET${n}_ADDRESS=${UA[$n]}"
    done
  } > "$OUT/net4.env"
}

# A run's exit trap and watchdog: on exit stop what the run started, and after TIMEOUT fail it.
arm_watchdog() {
  trap 'stop_pidfiles; drop_lock; kill ${WATCHDOG:-} 2>/dev/null' EXIT
  ( sleep "${TIMEOUT:-1500}"; kill -TERM $$ ) >/dev/null 2>&1 & WATCHDOG=$!
  trap 'echo "FAILED: timed out after ${TIMEOUT:-1500} s; logs in $OUT"; exit 1' TERM
}

# Every node's tip within $1 blocks of node 0's (and, given $2, its final height within $2 of its
# tip), the same block at the lowest final height on all four, no panic and no ERROR line. Sets
# T, F, H and ERR (each node's ERROR lines) for the report.
agreement() {
  local slack=$1 lag=${2:-} n lo
  for n in $NODES; do T[$n]=$(tip $n); F[$n]=$(fin $n); done
  lo=${F[0]}; for n in $NODES; do [ "${F[$n]}" -lt "$lo" ] && lo=${F[$n]}; done
  for n in $NODES; do
    [ $(( T[0] - T[n] )) -le "$slack" ] && [ $(( T[n] - T[0] )) -le "$slack" ] || fail "node$n tip ${T[$n]} vs node0 ${T[0]}"
    [ -z "$lag" ] || [ $(( T[n] - F[n] )) -le "$lag" ] || fail "node$n final height ${F[$n]} lags its tip ${T[$n]} by more than $lag"
    H[$n]=$(hash_at $n "$lo"); [ "${H[$n]}" = "${H[0]}" ] || fail "node$n has ${H[$n]} at final height $lo, node0 ${H[0]}"
    logs $n | grep -q panicked && fail "node$n panicked"
    ERR[$n]=$(logs $n | grep -c ' level=ERROR ')
    [ "${ERR[$n]}" = 0 ] || { fail "node$n logged ${ERR[$n]} ERROR lines"; logs $n | grep ' level=ERROR ' | cut -c1-240 | sort | uniq -c | sort -rn | head -5; }
  done
  say "agreement: tips ${T[*]}, final heights ${F[*]}, block at $lo ${H[0]:0:16}... on all four"
}

check() {
  arm_watchdog
  setup || { echo "FAILED during setup; logs in $OUT"; exit 1; }
  write_env

  #-- BFT keeps deciding and finality advances while the internal miners alone move the tip
  for n in $NODES; do D0[$n]=$(decided $n); F0[$n]=$(fin $n); done
  say "letting the internal miners run 30 s"; sleep 30; sample
  for n in $NODES; do
    [ "$(decided $n)" -gt "${D0[$n]}" ] || fail "node$n decided no TFC in 30 s"
    [ "$(fin $n)" -gt "${F0[$n]}" ] || fail "node$n's final height stayed at ${F0[$n]} for 30 s"
  done

  #-- a send after activation, wallet 0 (node 0) -> wallet 3 (node 3)
  w3=$(spendable 3)
  r=$(wtx 0 wallet_basic_send "[$SEND2,\"${UA[3]}\"]"); SEND2_TX=$(txid_of "$r")
  [ -n "$SEND2_TX" ] || fail "wallet0 -> wallet3 send: $r"
  say "send $SEND2 zats wallet0 -> wallet3: $SEND2_TX"
  [ -n "$SEND2_TX" ] && settle 3 $((w3 + SEND2))

  #-- restart node 3
  RN=3; DB=$(decided $RN); FB=$(fin $RN); TIP_RESTART=$(tip $RN)
  say "restart: stopping node$RN at tip $(tip $RN) fin $FB"
  p=$(cat "$OUT/node$RN.pid"); kill "$p"; while kill -0 "$p" 2>/dev/null; do sleep 1; done
  mv "$OUT/node$RN.log" "$OUT/node$RN.log.1"; mv "$OUT/node$RN.err" "$OUT/node$RN.err.1"
  sleep 5
  start_node $RN
  until [ "$(tip $RN)" -gt 0 ]; do [ "$(date +%s)" -lt "$DEADLINE" ] || break; sleep 2; done
  until [ $(( $(tip 0) - $(tip $RN) )) -le 2 ] && [ "$(fin $RN)" -gt "$FB" ] \
        && [ "$(cat "$OUT/node$RN.log" "$OUT/node$RN.err" | grep -c 'event=bft\.certificate_committed ')" -ge 1 ]; do
    [ "$(date +%s)" -lt "$DEADLINE" ] || { fail "node$RN did not rejoin: tip $(tip $RN) vs $(tip 0), fin $(fin $RN) vs $FB before"; break; }
    sleep 2
  done
  say "restart: node$RN back at tip $(tip $RN) fin $(fin $RN), $(cat "$OUT/node$RN.log" "$OUT/node$RN.err" | grep -c 'event=bft\.certificate_committed ') decisions since"
  cat "$OUT/node$RN.log" "$OUT/node$RN.err" | grep -q "crosslink bootstrap: PoW reached height" && fail "node$RN re-bootstrapped BFT after the restart"
  # Wallet 3 follows its node through the restart.
  # Wallet 3 redials its node and follows it again.
  # Its tip at the rejoin can still be ahead of where node3 stopped, so it must move past both.
  wt=$(num "$(wrpc 3 wallet_spendable_funds | jq -r '.result.tip_height // 0')"); wt2=$wt; t0=$(date +%s)
  [ "$wt" -gt "$TIP_RESTART" ] || wt=$TIP_RESTART
  while [ "$wt2" -le "$wt" ] && [ $(( $(date +%s) - t0 )) -lt 90 ]; do
    sleep 2; wt2=$(num "$(wrpc 3 wallet_spendable_funds | jq -r '.result.tip_height // 0')")
  done
  say "wallet3 tip_height $wt -> $wt2, $(( $(date +%s) - t0 )) s after node3 came back (stopped at $TIP_RESTART)"
  [ "$wt2" -gt "$wt" ] || fail "wallet3 stopped following node3 after its restart"

  #-- every transaction is mined, seen from node 2, and final there
  # Finality trails the tip by more than σ blocks, so the last send needs that long.
  t0=$(date +%s); h=$(tx_height 2 "$SEND2_TX")
  while [ "$(fin 2)" -lt "$h" ] && [ $(( $(date +%s) - t0 )) -lt 120 ]; do sleep 2; done
  sleep 10; sample
  F2=$(fin 2)
  for t in "faucet:$FAUCET_TX" "send:$SEND_TX" "bond0:${BOND_TX[0]}" "bond1:${BOND_TX[1]}" "bond2:${BOND_TX[2]}" "bond3:${BOND_TX[3]}" "send2:$SEND2_TX"; do
    name=${t%%:*}; id=${t#*:}; [ -n "$id" ] || { say "$name: no txid"; continue; }
    h=$(tx_height 2 "$id")
    say "$name $id mined at $h on node2, node2 final height $F2"
    [ "$h" -gt 0 ] || fail "node2 does not have $name $id in a block"
    [ "$h" -gt 0 ] && [ "$h" -le "$F2" ] || fail "$name at height $h is not final on node2 (final $F2)"
  done
  [ "$(spendable 2)" -ge "$SEND" ] || fail "wallet2 (node2) does not see the $SEND zats sent from wallet0"
  say "wallet2 spendable $(spendable 2), wallet3 spendable $(spendable 3)"
  roster=$(rpc 2 get_tfl_roster_zats | jq -c '.result' 2>/dev/null)
  say "node2 roster: $roster"

  #-- agreement
  agreement 2 66
  if [ $FAIL = 0 ]; then echo "PASS: 4-node net to tip ${T[0]}, final ${F[0]}, in $(( $(date +%s) - START )) s"; else echo "FAILED after $(( $(date +%s) - START )) s; logs in $OUT"; fi
  exit $FAIL
}

up() {
  # Any failure in setup stops what it started.
  trap 'if [ "${UP_OK:-0}" != 1 ]; then stop_pidfiles; drop_lock; fi' EXIT
  setup || { echo "FAILED during setup; logs in $OUT"; exit 1; }
  [ $FAIL = 0 ] || { echo "FAILED during setup; logs in $OUT"; exit 1; }
  write_env; UP_OK=1
  echo "UP: four nodes and wallets running; stop them with: $0 down"
  cat "$OUT/net4.env"
}

# Sourced, this file only defines.
[ "${BASH_SOURCE[0]}" = "$0" ] || return 0
case "$MODE" in
  check) check;;
  up) up;;
  status) sample;;
  down) stop_pidfiles; drop_lock; echo "down";;
  *) echo "usage: $0 check|up|status|down"; exit 2;;
esac
