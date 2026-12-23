#!/bin/bash
# Time-dilated three-node fork choice at sync: node 1 mines a long chain and node 2 a short one,
# apart, from the same genesis. Node 3 then starts with both as its peers and syncs. Both forks
# are deeper than the reorg limit, so whichever one node 3 follows past it, node 3 keeps. With
# FlyClient proofs (new_network/flyclient.rs) node 3 should take the long chain every time;
# without them the first chain to arrive wins. Needs a built zebrad and curl.
#
#   dilated_regtest/fork_sync.sh [LONG=2400] [SHORT=1200]
#
# Prints one line, `RESULT: long|short|none ...`, and exits 0 only for `long`.
# ZEBRAD=<path> runs another build, to compare with one that has no FlyClient.
# UPGRADE_AT=<height> is where Crosslink activates, inside both chains: a multiple of 150, 150 by default.
# SLOT=<0..7> gives a run its own ports and output folder, so several can run at once.
set -u
LONG=${1:-2400}; SHORT=${2:-1200}; SLOT=${SLOT:-0}; RPC=$(( 2 + SLOT ))
HERE=$(cd "$(dirname "$0")" && pwd); ROOT=$(cd "$HERE/.." && pwd); OUT=$HERE/out; [ "$SLOT" = 0 ] || OUT=$HERE/out/slot$SLOT
mkdir -p "$OUT"
case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) WIN=1; ROOT_TOML=$(cd "$ROOT" && pwd -W); OUT_TOML=$(cd "$OUT" && pwd -W);; *) WIN=0; ROOT_TOML=$ROOT; OUT_TOML=$OUT;; esac
DEFAULT_ZEBRAD=$ROOT/target/release-iter/zebrad; [ $WIN = 1 ] && DEFAULT_ZEBRAD=$DEFAULT_ZEBRAD.exe
ZEBRAD=${ZEBRAD:-$DEFAULT_ZEBRAD}
[ -x "$ZEBRAD" ] || { echo "no zebrad at $ZEBRAD"; exit 2; }
PID=()
# A run gets two minutes of wall clock, teardown included.
TIMEOUT=${TIMEOUT:-110}; START=$(date +%s); DEADLINE=$(( START + TIMEOUT ))
trap 'echo "RESULT: none (timed out after $TIMEOUT s; logs in $OUT)"; exit 1' TERM
( sleep $TIMEOUT; kill -TERM $$ ) >/dev/null 2>&1 & WATCHDOG=$!

past_deadline() { [ "$(date +%s)" -ge "$DEADLINE" ]; }
rpc() { past_deadline && return 1; curl -s -m $(( DEADLINE - $(date +%s) + 1 )) -X POST "http://127.0.0.1:8$RPC${1}2" -H 'content-type: application/json' -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"$2\",\"params\":${3:-[]}}"; }
tip() { t=$(rpc "$1" getblockchaininfo | sed -n 's/.*"blocks": *\([0-9]*\).*/\1/p'); case "$t" in ''|*[!0-9]*) t=0;; esac; echo "$t"; }
hash_at() { h=$(rpc "$1" getblockhash "[$2]" | sed -n 's/.*"result": *"\([0-9a-f]*\)".*/\1/p'); echo "${h:--}"; }
stop_nodes() {
  for p in "${PID[@]}"; do
    if [ $WIN = 1 ]; then taskkill //PID "$p" //F >/dev/null 2>&1; else kill "$p" 2>/dev/null; fi
  done
}
trap 'stop_nodes; kill $WATCHDOG 2>/dev/null' EXIT

ADDR1="\"[::ffff:127.0.0.1]:12${SLOT}01:-fCmrBqp:t8f7oazO_pKnFzFX6kb-CcibEpND6vj2uYyEIcYKjxg\""
ADDR2="\"[::ffff:127.0.0.1]:12${SLOT}02:-fCmrBqp:kadD12IIrFqeXeftIyVA3mgLY4WovpjYK7dgWlVjR0g\""
SEED=("" "This is node one." "This is node two." "This is node three.")
MINER=("" tmRB9AEVsxNAQsqtJPqJUje9KCaAijpS77z tmPFQuXDRqVx5H3nqTBWrh7Vj5UP4pCV5NJ tmPFQuXDRqVx5H3nqTBWrh7Vj5UP4pCV5NJ)
PEERS=("" "" "" "$ADDR1, $ADDR2")

start_node() {
  n=$1
  sed "s|@ROOT@|$ROOT_TOML|g; s|@OUT@|$OUT_TOML|g; s|@SLOT@|$SLOT|g; s|@RPC@|$RPC|g; s|@UPGRADE@|${UPGRADE_AT:-150}|g; s|@START@|$START|g; s|@N@|$n|g; s|@SEED@|${SEED[$n]}|g; s|@MINER@|${MINER[$n]}|g; s|@PEERS@|${PEERS[$n]}|g" "$HERE/fork_node.toml.in" > "$OUT/fork$n.toml"
  # A throwaway seed, so the node does not open the wallet's first-run setup and wait on it.
  # It has a directory to itself because the node keeps its BFT log beside its seed.
  mkdir -p "$OUT/fork$n.id"; printf '%032d' "$n" > "$OUT/fork$n.id/secret.seed"
  if [ $WIN = 1 ]; then
    # The pid goes through a file, as in run.sh: a `$(...)` capture would wait on the node.
    powershell -NoProfile -Command "(Start-Process -FilePath '$(cygpath -w "$ZEBRAD")' -ArgumentList '-c','$(cygpath -w "$OUT/fork$n.toml")','start' -WorkingDirectory '$(cygpath -w "$ROOT")' -RedirectStandardOutput '$(cygpath -w "$OUT/fork$n.log")' -RedirectStandardError '$(cygpath -w "$OUT/fork$n.err")' -PassThru).Id | Set-Content -Encoding ascii '$(cygpath -w "$OUT/fork$n.pid")'" >/dev/null 2>&1 </dev/null
    PID[$n]=$(tr -dc '0-9' < "$OUT/fork$n.pid")
    [ -n "${PID[$n]}" ] || { echo "node$n did not start; see $OUT/fork$n.err"; exit 2; }
  else
    (cd "$ROOT" && "$ZEBRAD" -c "$OUT/fork$n.toml" start > "$OUT/fork$n.log" 2> "$OUT/fork$n.err") & PID[$n]=$!
  fi
  echo "node$n pid=${PID[$n]}"
}

mine_to() { # node, height
  while h=$(tip "$1") && [ "$h" -lt "$2" ] && ! past_deadline; do rpc "$1" generate "[$(( $2 - h ))]" >/dev/null; sleep 1; done
}

mkdir -p "$OUT"; rm -rf "$OUT"/fork[123] "$OUT"/fork[123].id; rm -f "$OUT"/fork?.log "$OUT"/fork?.err "$OUT"/fork?.pid
start_node 1; start_node 2
mine_to 1 "$LONG" & M1=$!
mine_to 2 "$SHORT"; wait $M1
LONG_HASH=$(hash_at 1 1); SHORT_HASH=$(hash_at 2 1)
echo "$(date +%T) long chain: $(tip 1) blocks, short chain: $(tip 2) blocks, after $(( $(date +%s) - START )) s"
[ "$(tip 1)" -ge "$LONG" ] && [ "$(tip 2)" -ge "$SHORT" ] || { echo "RESULT: none (the chains were not mined; see $OUT/fork1.log)"; exit 2; }
[ "$LONG_HASH" != "$SHORT_HASH" ] || { echo "RESULT: none (the two chains are the same)"; exit 2; }

start_node 3
# Node 3 has chosen once it holds the long chain, or sits at the short chain's tip with the
# short chain's first block, which by then is below its finalized tip.
CHOICE=none
while [ $(( DEADLINE - $(date +%s) )) -gt 8 ]; do
  T=$(tip 3); H=$(hash_at 3 1)
  if [ "$H" = "$LONG_HASH" ] && [ "$T" -ge "$LONG" ]; then CHOICE=long; break; fi
  if [ "$H" = "$SHORT_HASH" ] && [ "$T" -ge "$SHORT" ]; then
    # Give it a few seconds more: a node that could still reorg would move on from here.
    sleep 6; T=$(tip 3); H=$(hash_at 3 1)
    if [ "$H" = "$SHORT_HASH" ] && [ "$T" -le "$SHORT" ]; then CHOICE=short; break; fi
  fi
  sleep 1
done
PROOFS=$(cat "$OUT/fork3.log" "$OUT/fork3.err" 2>/dev/null | grep -c 'flyclient\.proven')
BYTES=$(cat "$OUT/fork3.log" "$OUT/fork3.err" 2>/dev/null | sed -n 's/.*flyclient\.proven.* bytes=\([0-9]*\).*/\1/p' | sort -n | tail -1)
echo "RESULT: $CHOICE (node3 tip $(tip 3), proofs verified $PROOFS, largest ${BYTES:-0} bytes, $(( $(date +%s) - START )) s)"
[ "$CHOICE" = long ]
