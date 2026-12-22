#!/bin/bash
# Real zebrads in a time-dilated regtest network, with the background prover on one node proving
# every decided TFC's certificate into the TFC tree and every final PoW block's new pointer into
# the PoW tree (zebra-state new_network/zkp_prover.rs). Built on net4.sh: N finalizers, each bonded
# from wallet 0's faucet funds before the roster height, BFT bootstrapped from the chain.
#
#   zkp_net.sh params   build Nova's public parameters for SEATS seats once and cache their
#                       commitment keys, from which run's prover rebuilds them in seconds
#   zkp_net.sh chain    fund, bond and mine the chain to just below BFT activation, in stages of
#                       at most STAGE seconds; rerun until it prints READY. Kept as a snapshot.
#   zkp_net.sh run      from a copy of the snapshot: activate BFT, prove, check, stop. Stops
#                       within CAP seconds of wall clock, teardown and log scanning included.
#
# N (default 4) finalizers, SEATS (default N) circuit seats, which is also the network's
# active_roster_max_n; node 0 proves. Needs zebrad and crosslink-wallet built with the ph*
# wrappers (Release), curl and python. Written for Git Bash on Windows; output in out/zkp_n<N>_s<SEATS>.
#
# Ports, node n: RPC 9432+10n, P2P 9433+10n (lightwalletd and wallet STP on P2P+10000..10002),
# crosslink network 13101+n, BFT 13401+n, wallet 0's RPC 9490.
set -u
MODE=${1:-run}
HERE=$(cd "$(dirname "$0")" && pwd); ROOT=$(cd "$HERE/.." && pwd); REPO=$(cd "$ROOT/.." && pwd)
N=${N:-4}; SEATS=${SEATS:-$N}
NAME=zkp_n${N}_s${SEATS}
OUT=$HERE/out/$NAME; SNAP=$OUT/snap; RUN=$OUT/run
PARAMS=${PARAMS:-$HERE/out/zkp_params}
ZEBRAD=${ZEBRAD:-$ROOT/target/release-iter/zebrad.exe}
WALLET=${WALLET:-$REPO/crosslink-wallet/target/release-iter/crosslink-wallet.exe}
MULT=${MULT:-20}
CAP=${CAP:-110}; STAGE=${STAGE:-105}
BOND=10000000
PERIOD=${PERIOD:-100}; WINDOW=${WINDOW:-80}; DELAY=${DELAY:-81}
STAKING=${STAKING:-100}; ROSTER=${ROSTER:-200}; ACTIVATION=${ACTIVATION:-300}
TFC_LEAVES=${TFC_LEAVES:-4}; POW_LEAVES=${POW_LEAVES:-4}   # PoW leaves past the marker
MINER=tmF1xjfhsSzhy55dmhorzTnKjtHhZmPKzts
SEEDS=("This is node one." "This is node two." "This is node three." "This is node four." "This is node five." "This is node six." "This is node seven.")
NODES=$(seq 0 $((N - 1)))
rpc_port() { echo $((9432 + 10 * $1)); }
p2p_port() { echo $((9433 + 10 * $1)); }
net_port() { echo $((13101 + $1)); }
WPORT=9490
win() { cygpath -m "$1"; }

left() { if [ -n "${DEADLINE:-}" ]; then l=$(( DEADLINE - $(date +%s) )); [ $l -gt 20 ] && l=20; [ $l -lt 1 ] && l=1; echo $l; else echo 20; fi; }
rpc() { curl -s -m "$(left)" -X POST "http://127.0.0.1:$(rpc_port "$1")" -H 'content-type: application/json' -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"$2\",\"params\":${3:-[]}}"; }
wrpc() { curl -s -m "$(left)" -X POST "http://127.0.0.1:$WPORT" -H 'content-type: application/json' -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"$1\",\"params\":${2:-[]}}"; }
num() { case "$1" in ''|*[!0-9]*) echo 0;; *) echo "$1";; esac; }
# jx <python expression over the reply j and its result r> <default>: one value from a JSON-RPC reply.
jx() {
  python -c "import sys, json
try: j = json.load(sys.stdin)
except Exception: j = {}
r = j.get('result') if isinstance(j, dict) else None
try: v = $1
except Exception: v = None
print(sys.argv[1] if v is None else json.dumps(v) if isinstance(v, (dict, list)) else v)" "$2"
}
tip() { num "$(rpc "$1" getblockcount | jx r 0)"; }
fin() { num "$(rpc "$1" get_tfl_final_block_height_and_hash | jx "r['height']" 0)"; }
hash_at() { rpc "$1" getblockhash "[$2]" | jx r -; }
spendable() { num "$(wrpc wallet_spendable_funds | jx "r['spendable_zats']" 0)"; }
positions() { num "$(wrpc wallet_staking_positions | jx "sum(len(v) for v in r['active'].values())" 0)"; }
mempool() { num "$(rpc 0 getrawmempool | jx "len(r)" 0)"; }
say() { echo "$(date +%T) $*"; }
over() { [ "$(date +%s)" -ge "$DEADLINE" ]; }

need_ports_free() {
  local busy=""
  for n in $NODES; do
    for p in $(rpc_port $n) $(p2p_port $n) $(( $(p2p_port $n) + 10000 )) $(( $(p2p_port $n) + 10001 )) $(( $(p2p_port $n) + 10002 )) $(net_port $n); do
      netstat -ano 2>/dev/null | grep -qE "[:.]$p +.*LISTENING|UDP +[^ ]*[:.]$p " && busy="$busy $p"
    done
  done
  [ -z "$busy" ] || { echo "ports in use:$busy; stop what holds them or change the port bases"; exit 2; }
}

# The peer strings follow from each node's seed string alone; read from a node's own log line.
peer_of() { grep 'event=network.listening ' "$1" | grep -o ' address=[^ ]*' | head -1 | sed 's/.*address=//; s/"//g'; }

render() {  # render <dir> <n> <peers> <prover-line>
  sed "s|@DIR@|$(win "$1")|g; s|@N@|$2|g; s|@START@|$START|; s|@MULT@|$MULT|; s|@MINER@|$MINER|;
       s|@P2P@|$(p2p_port $2)|; s|@RPC@|$(rpc_port $2)|; s|@BFT@|$((13401 + $2))|; s|@NET@|$(net_port $2)|;
       s|@STAKING@|$STAKING|; s|@ROSTER@|$ROSTER|; s|@ACTIVATION@|$ACTIVATION|; s|@PERIOD@|$PERIOD|;
       s|@WINDOW@|$WINDOW|; s|@DELAY@|$DELAY|; s|@SEATS@|$SEATS|; s|@SEED@|${SEEDS[$2]}|;
       s|@PEERS@|$3|; s|@PROVER@|$4|" "$HERE/zkp_net.toml.in" > "$1/node$2.toml"
}
start_node() {  # start_node <dir> <n>
  (cd "$1" && exec "$ZEBRAD" -c "$(win "$1/node$2.toml")" start > "$1/node$2.log" 2> "$1/node$2.err" < /dev/null) &
  echo $! > "$1/node$2.pid"
}
peers_for() {  # peers_for <n>: the other nodes' peer strings, from $KEYFILE
  local out="" m
  for m in $NODES; do
    [ "$m" = "$1" ] && continue
    out="$out${out:+, }\"[::ffff:127.0.0.1]:$(net_port $m):$(sed -n "$((m + 1))p" "$KEYFILE")\""
  done
  echo "$out"
}
stop_dir() {  # stop every process whose pid file is in <dir>
  local pids="" p f
  for f in "$1"/*.pid; do [ -f "$f" ] && { pids="$pids $(cat "$f")"; rm -f "$f"; }; done
  [ -n "$pids" ] || return 0
  kill $pids 2>/dev/null
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    alive=""; for p in $pids; do kill -0 "$p" 2>/dev/null && alive="$alive $p"; done
    [ -z "$alive" ] && return 0; sleep 0.5
  done
  kill -9 $alive 2>/dev/null
}
wait_rpc() {  # wait_rpc <n>
  until rpc "$1" getblockcount | grep -q '"result"'; do over && return 1; sleep 0.5; done
}

params() {
  [ -x "$ZEBRAD" ] || { echo "no zebrad at $ZEBRAD"; exit 2; }
  f=$PARAMS/crosslink_zkp_commitment_keys_${SEATS}_seats.bin
  [ -f "$f" ] && echo "already built: $f ($(stat -c %s "$f") bytes); timing a node's load of it"
  need_ports_free
  D=$OUT/params_node; rm -rf "$D"; mkdir -p "$D/seed0" "$PARAMS"
  START=$(date +%s); DEADLINE=$(( START + ${PARAMS_TIMEOUT:-900} ))
  render "$D" 0 "" "zkp_prover_params = \"$(win "$PARAMS")\""
  trap 'stop_dir "$D"' EXIT
  start_node "$D" 0
  until grep -q 'zkp prover: saved [0-9]* bytes of public parameters\|zkp prover: loaded public parameters' "$D/node0.log" 2>/dev/null; do
    grep -q 'could not save\|shutting down Zebra due to an error' "$D/node0.log" "$D/node0.err" 2>/dev/null && break
    kill -0 "$(cat "$D/node0.pid")" 2>/dev/null || { echo "FAIL: the node exited:"; tail -2 "$D/node0.err" | cut -c1-300; exit 1; }
    over && { echo "FAIL: no parameters after ${PARAMS_TIMEOUT:-900} s"; exit 1; }
    sleep 2
  done
  grep -o 'zkp prover: [^"]*' "$D/node0.log" | head -3
  [ -f "$f" ] && echo "PARAMS: $f" || { echo "FAIL: no file at $f; see $D"; exit 1; }
}

# One stage of the chain's preparation: as far as it gets in STAGE seconds; READY once the chain
# sits just below activation with every finalizer bonded.
chain() {
  [ -x "$ZEBRAD" ] || { echo "no zebrad at $ZEBRAD"; exit 2; }
  [ -x "$WALLET" ] || { echo "no crosslink-wallet at $WALLET"; exit 2; }
  [ -f "$SNAP/READY" ] && { echo "READY already: $SNAP"; exit 0; }
  need_ports_free
  T0=$(date +%s); DEADLINE=$(( T0 + STAGE ))
  mkdir -p "$SNAP"; KEYFILE=$SNAP/keys
  trap 'stop_dir "$SNAP"' EXIT
  if [ ! -f "$SNAP/meta" ]; then
    # Discovery boot: each node once without peers, for its peer string.
    rm -rf "$SNAP"/*; START=$T0
    for n in $NODES; do mkdir -p "$SNAP/seed$n"; render "$SNAP" $n "" ""; start_node "$SNAP" $n; done
    : > "$KEYFILE"
    for n in $NODES; do
      until k=$(peer_of "$SNAP/node$n.log") && [ -n "$k" ]; do over && { echo "FAIL: node$n printed no peer string"; exit 1; }; sleep 0.5; done
      echo "$k" | sed 's/.*:\([^:]*:[^:]*\)$/\1/' >> "$KEYFILE"
    done
    stop_dir "$SNAP"
    echo "START=$START" > "$SNAP/meta"
    say "peer strings: $(tr '\n' ' ' < "$KEYFILE")"
  fi
  . "$SNAP/meta"
  for n in $NODES; do render "$SNAP" $n "$(peers_for $n)" ""; start_node "$SNAP" $n; done
  for n in $NODES; do wait_rpc $n || { echo "PARTIAL: node$n RPC not up"; exit 1; }; done
  mkdir -p "$SNAP/w0"
  (exec "$WALLET" --headless --stp "$(grep -o 'Crosslink STP address: [^ "]*' "$SNAP/node0.log" | head -1 | cut -d' ' -f4)" --faucet \
     --rpc-listen "127.0.0.1:$WPORT" --seed-file "$(win "$SNAP/w0/wallet.seed")" > "$SNAP/wallet0.log" 2> "$SNAP/wallet0.err" < /dev/null) &
  echo $! > "$SNAP/wallet0.pid"
  until wrpc wallet_spendable_funds | grep -q '"result"'; do over && { echo "PARTIAL: wallet not up"; exit 1; }; sleep 1; done
  until [ "$(num "$(wrpc wallet_spendable_funds | jx "r['tip_height']" 0)")" -ge "$(tip 0)" ]; do over && { echo "PARTIAL: wallet behind"; exit 1; }; sleep 1; done
  say "stage at tip $(tip 0), spendable $(spendable), positions $(positions)"
  gen() { rpc 0 generate "[$1]" > /dev/null; }
  # Funding, as d28_network.py: the faucet spends shielded notes, so mature the miner's shield first.
  if [ "$(positions)" -lt "$N" ] && [ "$(spendable)" -lt $(( (N - $(positions)) * BOND + 1000000 )) ]; then
    if [ ! -f "$SNAP/shielded" ]; then
      [ "$(tip 0)" -lt 40 ] && gen $(( 40 - $(tip 0) ))
      until [ "$(mempool)" -gt 0 ]; do over && { echo "PARTIAL: no miner shield in the mempool yet; wallet: $(wrpc wallet_spendable_funds | jx r -)"; exit 1; }; sleep 1; done
      gen 3
      until [ "$(num "$(wrpc wallet_spendable_funds | jx "r['tip_height']" 0)")" -ge "$(tip 0)" ]; do over && { echo "PARTIAL: wallet behind"; exit 1; }; sleep 1; done
      sleep 2; touch "$SNAP/shielded"
    fi
    while [ "$(spendable)" -lt $(( N * BOND + 1000000 )) ]; do
      [ $(( DEADLINE - $(date +%s) )) -gt 25 ] || { echo "PARTIAL: rerun to finish funding"; exit 1; }
      before=$(spendable)
      say "faucet: $(wrpc requestfaucetdonation "[{\"address\":\"$(wrpc wallet_spendable_funds | jx "r['address']" '')\"}]" | jx "j.get('error') if r is None else r" -)"
      until [ "$(mempool)" -gt 0 ]; do over && { echo "PARTIAL: faucet transaction not in the mempool"; exit 1; }; sleep 1; done
      until [ "$(spendable)" -gt "$before" ]; do over && { echo "PARTIAL: faucet funds not mature"; exit 1; }; gen 1; sleep 1; done
    done
  fi
  [ "$(tip 0)" -lt "$STAKING" ] && gen $(( STAKING - $(tip 0) ))
  while [ "$(positions)" -lt "$N" ]; do
    [ "$(tip 0)" -lt $(( STAKING + WINDOW - 2 )) ] || { echo "FAIL: bonds missed the staking window; delete $SNAP and start again"; exit 1; }
    [ $(( DEADLINE - $(date +%s) )) -gt 25 ] || { echo "PARTIAL: rerun to place the remaining bonds"; exit 1; }
    k=$(positions); n=$k
    f=$(grep -o "event=finalizer\.address .*address=zfinv1[A-Za-z0-9_-]*" "$SNAP/node$n.log" | head -1 | sed 's/.*address=//')
    [ -n "$f" ] || { echo "FAIL: node$n logged no finalizer address"; exit 1; }
    cmd=$(printf '{"CreateNewDelegationBond":{"amount_zats":%s,"target_finalizer":"%s"}}' "$BOND" "$f")
    say "bond -> node$n: $(wrpc wallet_staking_action "[$cmd]" | jx "j.get('error') if r is None else r" -)"
    until [ "$(positions)" -gt "$k" ]; do over && { echo "PARTIAL: bond to node$n not confirmed"; exit 1; }; [ "$(mempool)" -gt 0 ] && gen 1; sleep 1; done
    until [ "$(spendable)" -ge $(( (N - k - 1) * BOND + 1000000 )) ] || [ $((k + 1)) -ge "$N" ]; do over && { echo "PARTIAL: change not spendable"; exit 1; }; gen 1; sleep 1; done
  done
  [ "$(tip 0)" -lt "$ROSTER" ] || [ "$(positions)" -ge "$N" ] || { echo "FAIL: bonds past the roster height"; exit 1; }
  target=$(( ACTIVATION - 2 ))
  while [ "$(tip 0)" -lt "$target" ]; do
    over && { echo "PARTIAL: rerun to mine on to $target"; exit 1; }
    h=$(tip 0); b=$(( target - h )); [ $b -gt 10 ] && b=10; gen $b
  done
  for n in $NODES; do until [ "$(tip $n)" -ge "$target" ]; do over && { echo "PARTIAL: node$n behind"; exit 1; }; sleep 0.5; done; done
  say "positions $(positions), tips $(for n in $NODES; do printf '%s ' "$(tip $n)"; done)"
  echo "TIP_TIME=$(rpc 0 getblock "[\"$(hash_at 0 "$target")\",1]" | jx "r['time']" 0)" >> "$SNAP/meta"
  stop_dir "$SNAP"; trap - EXIT
  touch "$SNAP/READY"
  echo "READY: $SNAP at height $target in $(( $(date +%s) - T0 )) s"
}

run() {
  T0=$(date +%s); DEADLINE=$(( T0 + CAP - 10 ))   # the rest is for teardown and the log scan
  [ -f "$SNAP/READY" ] || { echo "no snapshot: run $0 chain until it prints READY"; exit 2; }
  PROVE=${PROVE:-1}   # PROVE=0: the same network without the prover, to time BFT alone.
  # IN_RUN=1: node 0 builds the parameters inside the run, in an empty folder of its own.
  [ "${IN_RUN:-0}" = 1 ] && { PARAMS=$OUT/run_params; rm -rf "$PARAMS"; }
  [ "$PROVE" = 0 ] || [ "${IN_RUN:-0}" = 1 ] || [ -f "$PARAMS/crosslink_zkp_commitment_keys_${SEATS}_seats.bin" ] || { echo "no parameters: run $0 params"; exit 2; }
  need_ports_free
  KEYFILE=$SNAP/keys; . "$SNAP/meta"
  rm -rf "$RUN"; mkdir -p "$RUN"
  for n in $NODES; do cp -r "$SNAP/state$n" "$SNAP/seed$n" "$RUN/"; done
  # Apparent time picks up just past the snapshot's tip: START solves START + (now - START) * MULT = tip + 30.
  now=$(date +%s); START=$(( (MULT * now - TIP_TIME - 30) / (MULT - 1) ))
  trap 'stop_dir "$RUN"; kill ${SAMPLER:-} 2>/dev/null' EXIT
  for n in $NODES; do
    prover=""; [ "$n" = 0 ] && [ "$PROVE" != 0 ] && prover="zkp_prover_params = \"$(win "$PARAMS")\""
    render "$RUN" $n "$(peers_for $n)" "$prover"; start_node "$RUN" $n
  done
  for n in $NODES; do wait_rpc $n || break; done
  # Read once node 0 answers RPC: before its subshell has exec'd zebrad, the Windows pid is the shell's.
  WINPID=$(cat "/proc/$(cat "$RUN/node0.pid")/winpid" 2>/dev/null)
  ( peak=0; while :; do
      kb=$(tasklist //FI "PID eq $WINPID" //FO CSV //NH 2>/dev/null | awk -F'","' '{gsub(/[^0-9]/,"",$5); print $5}')
      [ -n "$kb" ] && [ "$kb" -gt "$peak" ] && { peak=$kb; echo "$peak" > "$RUN/node0.peak_kb"; }
      sleep 1
    done ) & SAMPLER=$!
  say "nodes up in $(( $(date +%s) - T0 )) s at tip $(tip 0)"
  # PoW never pauses once stake is placed (DILATED_REGTEST.md): a block every PACE seconds.
  PACE=${PACE:-1.5}   # Slower mining leaves node 0 more CPU for the prover's parameters.
  last=0; STALLS=""; for n in $NODES; do D[$n]=0; done
  # The leaves the last verification of <tree>'s running proof covered, 0 if it failed.
  verified_leaves() { grep -o "zkp prover: verified tree=$1 leaves=[0-9]* verified=true" "$RUN/node0.log" | tail -1 | grep -o 'leaves=[0-9]*' | cut -d= -f2 | grep . || echo 0; }
  while ! over; do
    # Mined on the last node: node 0's RPC answers slowly while it makes the prover's parameters.
    rpc $(( N - 1 )) generate '[1]' > /dev/null; sleep "$PACE"
    t=$(( $(date +%s) - T0 ))
    # Once proving has begun, look every second for the stop condition; before, every ten.
    if [ $(( t / 10 )) -gt "$last" ] || { grep -q 'zkp prover: proved' "$RUN/node0.log" && [ "$t" -gt "${lastq:-0}" ]; }; then
      lastq=$t
      [ $(( t / 10 )) -gt "$last" ] || { [ "$(verified_leaves Tfc)" -ge "$TFC_LEAVES" ] && [ "$(verified_leaves Pow)" -gt "$POW_LEAVES" ] && [ "${STOP_EARLY:-1}" = 1 ] && break; continue; }
      last=$(( t / 10 ))
      L=$RUN/node0.log
      tp=$(grep -c 'zkp prover: proved tree=Tfc' "$L"); pp=$(grep -c 'zkp prover: proved tree=Pow' "$L")
      line="t=${t}s tip=$(tip 0) fin=$(fin 0) proven tfc=$tp pow=$pp decided"
      # BFT decides throughout: once a node has decided, every ten seconds it decides again.
      for n in $NODES; do
        d=$(grep -c 'event=bft\.certificate_committed ' "$RUN/node$n.log"); line="$line $d"
        [ "${D[$n]}" -gt 0 ] && [ "$d" -le "${D[$n]}" ] && STALLS="$STALLS node$n@${t}s"
        D[$n]=$d
      done
      say "$line"
      [ "$(verified_leaves Tfc)" -ge "$TFC_LEAVES" ] && [ "$(verified_leaves Pow)" -gt "$POW_LEAVES" ] && [ "${STOP_EARLY:-1}" = 1 ] && break
    fi
  done
  # The nodes' final state, asked of all nodes at once to keep teardown short.
  # A bare wait would also wait for the memory sampler, which never ends.
  Q=""; for n in $NODES; do ( echo "$(tip $n) $(fin $n)" > "$RUN/final$n" ) & Q="$Q $!"; done; wait $Q
  for n in $NODES; do read -r T[$n] F[$n] < "$RUN/final$n"; done
  lo=${F[0]}; for n in $NODES; do [ "${F[$n]}" -lt "$lo" ] && lo=${F[$n]}; done
  Q=""; for n in $NODES; do ( hash_at $n "$lo" > "$RUN/hash$n" ) & Q="$Q $!"; done; wait $Q
  for n in $NODES; do H[$n]=$(cat "$RUN/hash$n"); done
  kill $SAMPLER 2>/dev/null; SAMPLER=""
  stop_dir "$RUN"; trap - EXIT
  END=$(date +%s)

  FAIL=0; fail() { echo "FAIL: $*"; FAIL=1; }
  L=$RUN/node0.log
  echo "--- leaves proven by node0 (tree index signatures step_ms) ---"
  grep -o 'zkp prover: proved tree=[^"]*' "$L" | sed 's/zkp prover: proved //' | \
    awk '{ for (i = 1; i <= NF; i++) { split($i, kv, "="); v[kv[1]] = kv[2] } printf "%-4s %3s  sigs=%s  step_ms=%s  sign_ms=%s  %s%s ed25519=%s\n", v["tree"], v["index"], v["signatures"], v["step_ms"], (v["sign_ms"] ? v["sign_ms"] : "-"), (v["bft_height"] ? "bft_height=" v["bft_height"] : "marker"), (v["pow_height"] ? " pow_height=" v["pow_height"] : ""), (v["ed25519_signatures"] ? v["ed25519_signatures"] : "-"); delete v }'
  echo "--- verifications of the running proofs ---"
  grep -o 'zkp prover: verified tree=[^"]*' "$L" | sed 's/zkp prover: //'
  grep -o 'zkp prover: \(loaded\|built\) public parameters[^"]*' "$L" | head -1
  echo "  node started $(grep -o '^ts=[^ ]*' "$L" | head -1 | cut -c4-), parameters ready $(grep 'zkp prover: \(loaded\|built\) public parameters' "$L" | grep -o '^ts=[^ ]*' | head -1 | cut -c4-)"
  echo "--- signatures per certificate ---"
  grep -o 'zkp prover: proved tree=[A-Za-z]* index=[0-9]* [^"]*signatures=[0-9]*' "$L" | grep -v marker | grep -o ' signatures=[0-9]*' | sort | uniq -c
  echo "--- Ed25519 signatures per certificate on chain ---"
  grep -o 'ed25519_signatures=[0-9]*' "$L" | sort | uniq -c
  tp=$(grep -c 'zkp prover: proved tree=Tfc' "$L"); pp=$(grep -c 'zkp prover: proved tree=Pow' "$L")
  [ "$tp" -ge "$TFC_LEAVES" ] || fail "node0 proved $tp TFC tree leaves, under $TFC_LEAVES"
  [ "$pp" -gt "$POW_LEAVES" ] || fail "node0 proved $((pp > 0 ? pp - 1 : 0)) PoW tree leaves past the marker, under $POW_LEAVES"
  for tree in Tfc Pow; do
    v=$(grep -o "zkp prover: verified tree=$tree [^\"]*" "$L" | tail -1)
    a=$(grep -o "zkp prover: audit tree=$tree [^\"]*" "$L" | tail -1)
    say "$tree: last verification: ${v#zkp prover: verified }; last audit: ${a#zkp prover: audit }"
    need=$TFC_LEAVES; [ $tree = Pow ] && need=$(( POW_LEAVES + 1 ))
    echo "$v" | grep -q 'verified=true' && [ "$(echo "$v" | grep -o 'leaves=[0-9]*' | cut -d= -f2)" -ge "$need" ] || fail "the $tree tree's running proof was not verified at $need leaves or more"
    echo "$a" | grep -q 'match=true' || fail "the $tree tree's proven leaves are not the chain's"
  done
  for n in $NODES; do
    d=$(grep -c 'event=bft\.certificate_committed ' "$RUN/node$n.log")
    lastd=$(grep 'event=bft\.certificate_committed ' "$RUN/node$n.log" | tail -1 | grep -o '^ts=[^ ]*' | cut -c4-)
    say "node$n tip=${T[$n]} fin=${F[$n]} decided=$d last_decision=${lastd:-none} hash@$lo=${H[$n]:0:16}"
    [ "$d" -ge $(( TFC_LEAVES + 1 )) ] || fail "node$n decided only $d TFCs"
    [ $(( T[0] - T[n] )) -le 2 ] && [ $(( T[n] - T[0] )) -le 2 ] || fail "node$n tip ${T[$n]} vs node0 ${T[0]}"
    [ "${H[$n]}" = "${H[0]}" ] || fail "node$n has another block at final height $lo"
    cat "$RUN/node$n.log" "$RUN/node$n.err" | grep -q panicked && fail "node$n panicked"
    bad=$(cat "$RUN/node$n.log" "$RUN/node$n.err" | grep -c ' level=ERROR ')
    [ "$bad" = 0 ] || { fail "node$n logged $bad ERROR lines"; cat "$RUN/node$n.log" "$RUN/node$n.err" | grep ' level=ERROR ' | head -3; }
  done
  [ -z "$STALLS" ] || fail "BFT decided nothing in a ten-second window:$STALLS"
  echo "node0 peak working set (sampled each second): $(( $(cat "$RUN/node0.peak_kb" 2>/dev/null || echo 0) / 1024 )) MB"
  echo "wall time: $(( $(date +%s) - T0 )) s (nodes stopped at $(( END - T0 )) s)"
  if [ $FAIL = 0 ]; then echo "PASS"; else echo "FAILED; logs in $RUN"; fi
  exit $FAIL
}

case "$MODE" in
  params) params;;
  chain) chain;;
  run) run;;
  *) echo "usage: $0 params|chain|run"; exit 2;;
esac
