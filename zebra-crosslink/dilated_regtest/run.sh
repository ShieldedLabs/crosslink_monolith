#!/bin/bash
# Time-dilated two-node regtest: funds node 0's wallet, bonds stake to both finalizers before the
# bootstrap roster height, mines at BFT's pace to TARGET, and checks that BFT bootstrapped, decides
# blocks and keeps the final height near the tip. Needs a built zebrad (phuild.bat zebra-crosslink
# Release Win64 -p zebrad), a built crosslink-wallet (cargo build --bin
# crosslink-wallet in crosslink-wallet/), curl and jq. See DILATED_REGTEST.md at the repository root.
#
# The wallet is a separate headless crosslink-wallet linked to node 0 over STP. It holds the
# built-in faucet (the miner's wallet) and serves the wallet_* JSON-RPCs on WALLET_RPC_PORT.
#
#   dilated_regtest/run.sh [TARGET=1501]
#
# LOSE_BACKUP=<n> deletes node n's non-finalized backup between the stop and the restart, so that
# node restarts holding BFT decisions whose snapshots it no longer has. It must resume BFT below
# them and catch up rather than exit.
#
# Mining never pauses once stake is placed: an idle tip makes every BFT proposal empty and the
# round timeouts grow with the round number, so a pause of minutes costs minutes more to recover.
set -u
TARGET=${1:-1501}
LOSE_BACKUP=${LOSE_BACKUP:-}
HERE=$(cd "$(dirname "$0")" && pwd); ROOT=$(cd "$HERE/.." && pwd); OUT=$HERE/out
case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) WIN=1; ROOT_TOML=$(cd "$ROOT" && pwd -W);; *) WIN=0; ROOT_TOML=$ROOT;; esac
ZEBRAD=$ROOT/target/release-iter/zebrad; [ $WIN = 1 ] && ZEBRAD=$ZEBRAD.exe
[ -x "$ZEBRAD" ] || { echo "no zebrad at $ZEBRAD"; exit 2; }
WALLET=${WALLET:-$ROOT/../crosslink-wallet/target/debug/crosslink-wallet}; [ $WIN = 1 ] && WALLET=${WALLET%.exe}.exe
[ -x "$WALLET" ] || { echo "no crosslink-wallet at $WALLET"; exit 2; }
WALLET_RPC_PORT=${WALLET_RPC_PORT:-8252}
BOND=10000000; FUNDING_HEIGHT=150; STAKING_HEIGHT=300; ROSTER_HEIGHT=450; ACTIVATION_HEIGHT=1451
PORT=(8232 8242); PID=(); FAIL=0
# A run gets three minutes of wall clock, pass or fail. The signal is only handled between
# commands, so no RPC may outlast the deadline.
TIMEOUT=${TIMEOUT:-180}; DEADLINE=$(( $(date +%s) + TIMEOUT ))
trap 'echo "FAILED: timed out after $TIMEOUT s; logs in $OUT"; exit 1' TERM
( sleep $TIMEOUT; kill -TERM $$ ) >/dev/null 2>&1 & WATCHDOG=$!

rpc() { curl -s -m $(( DEADLINE - $(date +%s) + 1 )) -X POST "http://127.0.0.1:${PORT[$1]}" -H 'content-type: application/json' -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"$2\",\"params\":${3:-[]}}"; }
# The wallet's JSON-RPC: `wrpc METHOD [PARAMS]`.
wrpc() { curl -s -m $(( DEADLINE - $(date +%s) + 1 )) -X POST "http://127.0.0.1:$WALLET_RPC_PORT" -H 'content-type: application/json' -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"$1\",\"params\":${2:-[]}}"; }
# The wallet's funds, without the moving tip height.
funds() { wrpc wallet_spendable_funds | jq -c '.result|del(.tip_height)'; }
# Never empty: an RPC that times out or answers unparseably reports 0, so a `-lt` against it
# stays a comparison instead of erroring out and ending the loop that made it.
tip() { t=$(rpc "$1" getblockchaininfo | jq -r '.result.blocks // 0' 2>/dev/null); case "$t" in ''|*[!0-9]*) t=0;; esac; echo "$t"; }
logs() { cat "$OUT"/node$1.log* "$OUT"/node$1.err* 2>/dev/null | tr -d '\r'; }
log() { echo "$(date +%T) tip=$(tip 0) $*"; }
fail() { echo "FAIL: $*"; FAIL=1; }
sample() {
  for n in 0 1; do
    L=$(logs $n)
    echo "$(date +%T) node$n tip=$(tip $n) fin=$(rpc $n get_tfl_final_block_height_and_hash | jq -r '.result.height // "-"') decided=$(echo "$L" | grep -c 'event=bft\.certificate_committed ') payouts=$(echo "$L" | grep -c 'PoS payout decision.*payout=true') advanced=$(echo "$L" | grep -c 'cert_advanced=true') errors=$(echo "$L" | grep -c ' level=ERROR ')"
  done
}
stop_nodes() {
  for p in "${PID[@]}"; do
    if [ $WIN = 1 ]; then taskkill //PID "$p" //F >/dev/null 2>&1; else kill "$p" 2>/dev/null; fi
  done
}
stop_wallet() {
  [ -n "${WALLET_PID:-}" ] || return 0
  if [ $WIN = 1 ]; then taskkill //PID "$WALLET_PID" //F >/dev/null 2>&1; else kill "$WALLET_PID" 2>/dev/null; fi
}
trap 'stop_wallet; stop_nodes; kill $WATCHDOG 2>/dev/null' EXIT

start_node() {
  n=$1
  sed "s|@ROOT@|$ROOT_TOML|g; s|@START@|$START|g" "$HERE/node$n.toml.in" > "$OUT/node$n.toml"
  if [ $WIN = 1 ]; then
    # The pid goes through a file rather than a `$(...)` capture: the node inherits PowerShell's
    # standard output, so when that is the capture's pipe the node holds it open for the whole
    # run and the capture never returns -- node 1 would never start. Sending both of PowerShell's
    # streams to the void leaves the node nothing worth inheriting.
    powershell -NoProfile -Command "(Start-Process -FilePath '$(cygpath -w "$ZEBRAD")' -ArgumentList '-c','$(cygpath -w "$OUT/node$n.toml")','start' -WorkingDirectory '$(cygpath -w "$ROOT")' -RedirectStandardOutput '$(cygpath -w "$OUT/node$n.log")' -RedirectStandardError '$(cygpath -w "$OUT/node$n.err")' -PassThru).Id | Set-Content -Encoding ascii '$(cygpath -w "$OUT/node$n.pid")'" >/dev/null 2>&1 </dev/null
    PID[$n]=$(tr -dc '0-9' < "$OUT/node$n.pid")
    [ -n "${PID[$n]}" ] || { echo "node$n did not start; see $OUT/node$n.err"; exit 2; }
  else
    # exec: the pid must be the node itself, not a subshell that a kill would leave it running under.
    (cd "$ROOT" && exec "$ZEBRAD" -c "$OUT/node$n.toml" start > "$OUT/node$n.log" 2> "$OUT/node$n.err") & PID[$n]=$!
  fi
  echo "node$n pid=${PID[$n]}"
}

start_wallet() { # $1: node 0's STP address
  # A fresh seed file per run: the wallet creates it, and an explicit seed_file never imports
  # the node's seed.
  rm -f "$OUT/wallet.seed" "$OUT/stp_identity.key"
  W_ARGS="--headless --stp $1 --faucet --rpc-listen 127.0.0.1:$WALLET_RPC_PORT --seed-file"
  if [ $WIN = 1 ]; then
    powershell -NoProfile -Command "(Start-Process -FilePath '$(cygpath -w "$WALLET")' -ArgumentList '$(echo $W_ARGS | sed "s/ /','/g")','$(cygpath -w "$OUT/wallet.seed")' -RedirectStandardOutput '$(cygpath -w "$OUT/wallet.log")' -RedirectStandardError '$(cygpath -w "$OUT/wallet.err")' -PassThru).Id | Set-Content -Encoding ascii '$(cygpath -w "$OUT/wallet.pid")'" >/dev/null 2>&1 </dev/null
    WALLET_PID=$(tr -dc '0-9' < "$OUT/wallet.pid")
  else
    "$WALLET" $W_ARGS "$OUT/wallet.seed" > "$OUT/wallet.log" 2> "$OUT/wallet.err" & WALLET_PID=$!
  fi
  echo "wallet pid=$WALLET_PID"
}

rm -rf "$OUT/state0" "$OUT/state1" "$OUT/key0" "$OUT/key1"; mkdir -p "$OUT/key0" "$OUT/key1"; rm -f "$OUT"/node?.log* "$OUT"/node?.err* "$OUT"/wallet.log "$OUT"/wallet.err
START=$(date +%s)
for n in 0 1; do start_node $n; done

# The finalizer addresses come from each node's own startup line.
for n in 0 1; do
  until FIN[$n]=$(logs $n | sed -n 's/.* event=finalizer\.address .* address=\(zfin[a-z]*1[02-9ac-hj-np-z]*\).*/\1/p' | head -1) && [ -n "${FIN[$n]}" ]; do sleep 2; done
  echo "node$n finalizer ${FIN[$n]:0:24}..."
done

until STP0=$(logs 0 | grep -o 'Crosslink STP address: [^ ]*' | head -1 | cut -d' ' -f4) && [ -n "$STP0" ]; do
  logs 0 | grep -q 'shutting down Zebra due to an error' && { echo "FAIL: node 0 did not start; see $OUT/node0.err"; exit 1; }
  sleep 2
done
start_wallet "$STP0"

#-- fund and stake, mining only as much as each step needs
until ua=$(wrpc wallet_spendable_funds | jq -r '.result.address // empty') && [ -n "$ua" ]; do log "waiting for the wallet"; sleep 3; done
# By the Crosslink activation height enough coinbase is mature, and no payment straddles the upgrade.
while [ "$(tip 0)" -lt "$FUNDING_HEIGHT" ]; do rpc 0 generate "[$(( FUNDING_HEIGHT - $(tip 0) ))]" >/dev/null; sleep 1; done
SNAP=$(funds)
log "faucet: $(wrpc requestfaucetdonation "[{\"address\":\"$ua\"}]" | jq -c '.result // .error')"
# Wait for the wallet's tx to reach the mempool, mine it in, mine until $1 zats are spendable.
# The internal miner can mine the tx between two looks at the mempool, so a change in the
# wallet's funds since $SNAP (taken before the action) also counts as arrival.
settle() {
  until [ "$(rpc 0 getrawmempool | jq -r '.result|length')" != 0 ] || [ "$(funds)" != "$SNAP" ]; do sleep 1; done
  rpc 0 generate '[2]' >/dev/null
  until s=$(wrpc wallet_spendable_funds | jq -r '.result.spendable_zats // empty') && [ -n "$s" ] && [ "$s" -ge "$1" ]; do rpc 0 generate '[1]' >/dev/null; sleep 2; done
}
settle $((2 * BOND + 1000000))
# Staking actions are illegal outside a staking day; this is the start of the second one.
while [ "$(tip 0)" -lt "$STAKING_HEIGHT" ]; do rpc 0 generate "[$(( STAKING_HEIGHT - $(tip 0) ))]" >/dev/null; sleep 1; done
for n in 0 1; do
  cmd=$(jq -cn --arg f "${FIN[$n]}" --argjson a "$BOND" '{Create:{amount_zats:$a,target_finalizer:$f}}')
  SNAP=$(funds)
  log "bond -> node$n: $(wrpc wallet_staking_action "[$cmd]" | jq -c 'if .error then .error else "submitted" end')"
  if [ $n = 0 ]; then settle $((BOND + 1000000)); else settle 0; fi
done
rpc 0 generate '[1]' >/dev/null
staked=$(tip 0); log "positions: $(wrpc wallet_staking_positions | jq -c '.result.active | map_values(length)')"
[ "$staked" -lt "$ROSTER_HEIGHT" ] || fail "bonds landed at height $staked, at or past the roster height $ROSTER_HEIGHT"

#-- mine to the restart point, restart both nodes against the same state, then mine on to TARGET
restart_nodes() {
  for k in 0 1; do DEC_BEFORE[$k]=$(logs $k | grep -c "event=bft\.certificate_committed "); done
  BEFORE=$(tip 0); echo "$(date +%T) restart: stopping both nodes at tip $BEFORE"
  stop_nodes
  for p in "${PID[@]}"; do
    if [ $WIN = 1 ]; then
      while [ "$(powershell -NoProfile -Command "(Get-Process -Id $p -ErrorAction SilentlyContinue | Measure-Object).Count" 2>/dev/null | tr -dc 0-9)" != 0 ]; do sleep 1; done
    else while kill -0 "$p" 2>/dev/null; do sleep 1; done; fi
  done
  # The new process truncates node$n.log, so the pre-restart logs move aside; `logs` globs both,
  # while the bare .log is what the post-restart checks read.
  for k in 0 1; do mv "$OUT/node$k.log" "$OUT/node$k.log.1"; mv "$OUT/node$k.err" "$OUT/node$k.err.1"; done
  if [ -n "$LOSE_BACKUP" ]; then
    echo "$(date +%T) restart: deleting node$LOSE_BACKUP's non-finalized backup"
    rm -rf "$OUT/state$LOSE_BACKUP/non_finalized_state"
  fi
  PID=()
  for k in 0 1; do start_node $k; done
  # The tip is not expected back at $BEFORE here: a hard kill drops whatever the non-finalized
  # state held above the committed height, and node 0 re-mines it in `mine_to`.
  for k in 0 1; do until [ "$(tip $k)" -gt 0 ]; do sleep 2; done; done
  echo "$(date +%T) restart: both nodes back at tip $(tip 0)"
}

mine_to() {
  # Below the activation height there is no BFT to wait for, so blocks go in as fast as the node
  # takes them. Above it BFT decides on the tip it sees, so every four blocks wait for the
  # next decision; mined faster, the tip leaves finality behind and the run measures nothing.
  while h=$(tip 0) && [ "$h" -lt "$1" ] && [ "$h" -lt "$ACTIVATION_HEIGHT" ]; do
    n=$(( $1 - h )); [ $n -gt 100 ] && n=100; [ $n -gt $(( ACTIVATION_HEIGHT - h )) ] && n=$(( ACTIVATION_HEIGHT - h ))
    rpc 0 generate "[$n]" >/dev/null
  done
  [ -z "${ACTIVATED_AT:-}" ] && [ "$h" -ge "$ACTIVATION_HEIGHT" ] && ACTIVATED_AT=$(date +%s)
  n=0
  while [ "$h" -lt "$1" ]; do
    d=$(decided); rpc 0 generate '[4]' >/dev/null; h=$((h + 4)); n=$((n + 1))
    w=0; while [ "$(decided)" = "$d" ] && [ $w -lt 15 ]; do sleep 0.2; w=$((w + 1)); done
    [ $((n % 6)) = 0 ] && sample
  done
  while [ "$(tip 0)" -lt "$1" ]; do rpc 0 generate '[1]' >/dev/null; done
}
decided() { cat "$OUT"/node0.log* 2>/dev/null | grep -c 'event=bft\.certificate_committed '; }
RESTART_HEIGHT=$(( (ACTIVATION_HEIGHT + TARGET) / 2 ))
mine_to "$RESTART_HEIGHT"
# A restart below the activation height would test nothing, so stop rather than report four
# confusing failures about a BFT chain that was never built.
[ "$(tip 0)" -gt "$ACTIVATION_HEIGHT" ] || { fail "mining stopped at $(tip 0), below the activation height $ACTIVATION_HEIGHT"; exit 1; }
sleep 2
restart_nodes
mine_to "$TARGET"
sleep 2; sample

#-- verdict
T0=$(tip 0); T1=$(tip 1)
[ "$T0" -ge "$TARGET" ] || fail "node0 tip $T0 < $TARGET"
[ $((T0 - T1)) -le 2 ] && [ $((T1 - T0)) -le 2 ] || fail "nodes out of sync: $T0 vs $T1"
logs 0 | grep -q "crosslink bootstrap: PoW reached height $ACTIVATION_HEIGHT" || fail "no BFT bootstrap on node0"
# Post-restart only: the bare .log/.err pair belongs to the second process.
for k in 0 1; do
  P=$(cat "$OUT/node$k.log" "$OUT/node$k.err" 2>/dev/null | tr -d "\r")
  h=$(echo "$P" | grep -o "crosslink restore: resuming BFT at height [0-9]*" | tail -1 | grep -o "[0-9]*$")
  [ -n "$h" ] || fail "node$k did not resume BFT from its database after the restart"
  echo "$P" | grep -q "crosslink bootstrap: PoW reached height" && fail "node$k re-bootstrapped BFT after the restart"
  # One decision may have committed without its row being written, so the resumed height is
  # allowed to be one short of what the pre-restart log counted. A node that lost its backup
  # resumes below the first decision whose snapshot went with it, and catches up from there.
  if [ "$k" = "$LOSE_BACKUP" ]; then
    echo "$P" | grep -o "BFT height [0-9]* finalizes [0-9a-f]*, which this state does not hold" | head -1
  else
    [ -z "$h" ] || [ "$h" -ge $(( ${DEC_BEFORE[$k]} - 1 )) ] || fail "node$k resumed BFT at height $h, behind the ${DEC_BEFORE[$k]} blocks it had decided"
  fi
  after=$(echo "$P" | grep -c "event=bft\.certificate_committed ")
  [ "$after" -ge 1 ] || fail "node$k decided no TFCs after the restart"
done
[ -z "$(find "$OUT" -name pos.chain 2>/dev/null)" ] || fail "a PoS store file still exists under $OUT"
for k in 0 1; do
  L=$(logs $k)
  echo "$L" | grep -q "panicked" && fail "node$k panicked"
  echo "$L" | grep -q "empty roster" && fail "node$k has an empty bootstrap roster"
  # The wallet's tree mismatch is the known noise DILATED_REGTEST.md describes.
  bad=$(echo "$L" | grep ' level=ERROR ' | grep -vc 'event=wallet\.tree_mismatch ')
  [ "$bad" = 0 ] || fail "node$k logged $bad unexpected ERROR lines"
  # Throughput is judged against wall-clock time, not blocks. BFT decides about one to two
  # TFCs a second here whatever the block rate, while mine_to's back-to-back `generate` sets the
  # block rate (35/s on a fast machine, a few per second on a slow one), so a per-block quota
  # passes or fails on the machine's RPC latency. Half a decision a second still fails a stalled
  # or much slower BFT; the final-height check below keeps finalization up with the tip.
  dec=$(echo "$L" | grep -c 'event=bft\.certificate_committed '); secs=$(( $(date +%s) - ${ACTIVATED_AT:-$START} ))
  need=$(( secs / 2 ))
  [ "$dec" -ge "$need" ] || fail "node$k decided $dec TFCs in the $secs s since activation, expected at least $need"
  fin=$(rpc $k get_tfl_final_block_height_and_hash | jq -r '.result.height // 0')
  [ $((T0 - fin)) -le 66 ] || fail "node$k final height $fin lags tip $T0 by more than 66"
done
if [ $FAIL = 0 ]; then echo "PASS: dilated regtest to height $T0 in $(( $(date +%s) - START )) s"; else echo "FAILED after $(( $(date +%s) - START )) s; logs in $OUT"; fi
exit $FAIL
