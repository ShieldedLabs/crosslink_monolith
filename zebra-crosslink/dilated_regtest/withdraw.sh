#!/bin/bash
# One-node time-dilated regtest of a staking bond's whole life under the single-transaction withdraw:
# create two bonds to the node's finalizer, retarget the small one to a finalizer nobody runs,
# withdraw it too early (refused) and then at the first legal height, find the block R that releases
# the payout, check R against the release rules, and spend the released note.
#
#   dilated_regtest/withdraw.sh
#
# Needs a built zebrad, curl and jq. ZEBRAD names the binary; the default is the release-iter build,
# zebra-crosslink/target/release-iter/zebrad(.exe). FeaturenetUpgrade1 to 4 activate at FNU1_HEIGHT to
# FNU4_HEIGHT, just after genesis, as on a new chain; the node passes them to its wallet.
# WITHDRAW_ACTION names the staking action that unbonds and withdraws in one transaction.
# TIMEOUT (default 110) is the wall-clock seconds after which the run stops the node and fails.
# Everything the run writes goes to dilated_regtest/out/withdraw/: the rendered config, the state
# directory, the node's logs and samples.txt, one line per observation of the chain:
#   tip_before finalized_height tip_after bond_status wallet_total wallet_spendable
set -u
HERE=$(cd "$(dirname "$0")" && pwd); ROOT=$(cd "$HERE/.." && pwd); OUT=$HERE/out/withdraw
case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) WIN=1; ROOT_TOML=$(cd "$ROOT" && pwd -W);; *) WIN=0; ROOT_TOML=$ROOT;; esac
EXE=; [ $WIN = 1 ] && EXE=.exe
ZEBRAD=${ZEBRAD:-$ROOT/target/release-iter/zebrad$EXE}
[ -x "$ZEBRAD" ] || { echo "no zebrad at $ZEBRAD"; exit 2; }

# The calendar. A staking day is the first WINDOW blocks of every PERIOD. The action delay must exceed
# the window, the staking height must start a day, and BFT activates more than 99 blocks after the
# roster height (the reorg limit). FNU1 to FNU4 are distinct because equal heights merge upgrades.
PERIOD=${PERIOD:-40}; WINDOW=${WINDOW:-24}; DELAY=${DELAY:-25}
STAKING_HEIGHT=${STAKING_HEIGHT:-80}; ROSTER_HEIGHT=${ROSTER_HEIGHT:-103}; ACTIVATION_HEIGHT=${ACTIVATION_HEIGHT:-203}
FNU1_HEIGHT=${FNU1_HEIGHT:-2}; FNU2_HEIGHT=${FNU2_HEIGHT:-3}; FNU3_HEIGHT=${FNU3_HEIGHT:-4}; FNU4_HEIGHT=${FNU4_HEIGHT:-5}
WITHDRAW_ACTION=${WITHDRAW_ACTION:-WithdrawDelegationBond}
# Bond amounts are powers of ten. L is ten times S, so the node's finalizer keeps 10/11 of the stake
# after S moves to a finalizer nobody runs, well above the 2/3 BFT needs.
L_ZATS=10000000; S_ZATS=1000000
# A live Nightly finalizer's address (the seed 45.32.186.234:12301, from the test
# finalizer_key_from_seed_keeps_live_identities in zcash_primitives/src/bft.rs). It is a valid
# capability and no node here runs it, so it stands for "a second finalizer".
PHANTOM=zfinv1XyBqy7TI36OmthAnK2sgFNjuSOEqTMkUziDbyY_p_-sONTrwkIetPKETwa3c8Xhkbg2ej_ToChbjEDl8cHuwX5mdQKCIdMCXx1bFhLWonMWyo12nOFxq3QYutz5M84UM

[ $((STAKING_HEIGHT % PERIOD)) = 0 ] && [ "$WINDOW" -le "$PERIOD" ] && [ "$DELAY" -gt "$WINDOW" ] \
  && [ "$STAKING_HEIGHT" -le "$ROSTER_HEIGHT" ] && [ $((ACTIVATION_HEIGHT - ROSTER_HEIGHT)) -ge 100 ] \
  && [ "$FNU1_HEIGHT" -gt 1 ] && [ "$FNU1_HEIGHT" -lt "$FNU2_HEIGHT" ] && [ "$FNU2_HEIGHT" -lt "$FNU3_HEIGHT" ] && [ "$FNU3_HEIGHT" -lt "$FNU4_HEIGHT" ] \
  || { echo "inconsistent calendar parameters"; exit 2; }

FAIL=0; PID=""
TIMEOUT=${TIMEOUT:-110}; START=$(date +%s); DEADLINE=$(( START + TIMEOUT ))
fail() { echo "FAIL: $*"; FAIL=1; }
ok() { echo "ok:   $*"; }
note() { echo "note: $*"; }
say() { echo "$(date +%T) $*"; }
( sleep "$TIMEOUT"; kill -TERM $$ ) >/dev/null 2>&1 & WATCHDOG=$!
stop_node() {
  [ -n "$PID" ] || return 0
  if [ $WIN = 1 ]; then taskkill //PID "$PID" //F >/dev/null 2>&1; else kill "$PID" 2>/dev/null; fi
}
trap 'stop_node; kill $WATCHDOG 2>/dev/null' EXIT
trap 'bail "timed out after $TIMEOUT s"' TERM

rpc() { # method [params-json] [max seconds]
  curl -s -m "${3:-20}" -X POST "http://127.0.0.1:8232" -H 'content-type: application/json' \
    -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"$1\",\"params\":${2:-[]}}"
}
num() { case "$1" in ''|*[!0-9]*) echo "${2:-0}";; *) echo "$1";; esac; }
tip() { num "$(rpc getblockcount | jq -r '.result // 0' 2>/dev/null)"; }
fin() { num "$(rpc get_tfl_final_block_height_and_hash | jq -r '.result.height // 0' 2>/dev/null)"; }
bond_field() { rpc getbondinfo "[\"$1\"]" | jq -r ".result.$2 // \"x\"" 2>/dev/null; }
logs() { cat "$OUT"/node0.log "$OUT"/node0.err 2>/dev/null | tr -d '\r'; }
in_day() { [ $(( $1 % PERIOD )) -lt "$WINDOW" ]; }
first_day_height_from() { h=$1; while ! in_day "$h"; do h=$((h + 1)); done; echo "$h"; }
funds() { # sets F_SPEND F_PEND F_COMM F_MAXSEND F_NOTES F_ADDR F_TOTAL
  j=$(rpc wallet_spendable_funds)
  F_SPEND=$(num "$(echo "$j" | jq -r '.result.spendable_zats // 0' 2>/dev/null)")
  F_PEND=$(num "$(echo "$j" | jq -r '.result.pending_zats // 0' 2>/dev/null)")
  F_COMM=$(num "$(echo "$j" | jq -r '.result.committed_zats // 0' 2>/dev/null)")
  F_MAXSEND=$(num "$(echo "$j" | jq -r '.result.max_send_zats // 0' 2>/dev/null)")
  F_NOTES=$(num "$(echo "$j" | jq -r '.result.eligible_note_count // 0' 2>/dev/null)")
  F_ADDR=$(echo "$j" | jq -r '.result.address // empty' 2>/dev/null)
  F_TOTAL=$((F_SPEND + F_PEND + F_COMM))
}
observe() { # one line into samples.txt: the chain and the wallet as seen between two reads of the tip
  t1=$(tip); f=$(fin); st=$(bond_field "$S_KEY" status); funds; t2=$(tip)
  echo "$t1 $f $t2 $st $F_TOTAL $F_SPEND" >> "$OUT/samples.txt"
}
action() { # JSON of one staking action; sets A_ERR (empty on success), A_TXID, A_KEY
  r=$(rpc wallet_staking_action "[$1]" 40)
  A_ERR=$(echo "$r" | jq -r 'if .error then (.error.message // "error") elif .result then "" else "no reply" end' 2>/dev/null)
  A_TXID=$(echo "$r" | jq -r '.result.txid // empty' 2>/dev/null); A_KEY=$(echo "$r" | jq -r '.result.bond_key // empty' 2>/dev/null)
}
withdraw_json() { jq -cn --arg k "$S_KEY" --arg a "$WITHDRAW_ACTION" '{($a): {bond_key: $k}}'; }
wait_tip() { while [ "$(tip)" -lt "$1" ]; do sleep 0.25; done; }

verdict() {
  echo "----"
  echo "heights: bond L=${L_C:-?} S=${S_C:-?}  retarget=${RM:-?}  withdraw U=${U:-?}  release R=${R:-?}  tip=$(tip)  final=$(fin)"
  echo "calendar: period $PERIOD, staking day = height % $PERIOD < $WINDOW, delay $DELAY, staking height $STAKING_HEIGHT, roster $ROSTER_HEIGHT, BFT activation $ACTIVATION_HEIGHT"
  days=; d=$STAKING_HEIGHT; top=$(( ${R:-${U:-${RM:-${S_C:-$STAKING_HEIGHT}}}} + PERIOD ))
  while [ "$d" -le "$top" ]; do days="$days [$d,$((d + WINDOW - 1))]"; d=$((d + PERIOD)); done
  echo "staking days:$days"
  L=$(logs)
  echo "$L" | grep -q "panicked" && fail "the node panicked"
  echo "$L" | grep -q "empty roster" && fail "the bootstrap roster was empty"
  e=$(echo "$L" | grep -c ' level=ERROR '); [ "$e" = 0 ] || { note "$e ERROR lines in the node log; first three:"; echo "$L" | grep ' level=ERROR ' | head -3 | cut -c1-300; }
  if [ "$(tip)" -gt "$ACTIVATION_HEIGHT" ]; then
    echo "$L" | grep -q "crosslink bootstrap: PoW reached height $ACTIVATION_HEIGHT" || fail "no BFT bootstrap at height $ACTIVATION_HEIGHT"
  fi
  echo "BFT decisions logged: $(echo "$L" | grep -c 'event=bft\.certificate_committed ')"
  if [ $FAIL = 0 ]; then echo "PASS: one-node withdraw run to height $(tip) in $(( $(date +%s) - START )) s"; else echo "FAILED after $(( $(date +%s) - START )) s; logs and samples.txt in $OUT"; fi
}
bail() { fail "$*"; verdict; exit 1; }

start_node() {
  sed "s|@ROOT@|$ROOT_TOML|g; s|@OUT@|$ROOT_TOML/dilated_regtest/out/withdraw|g; s|@START@|$START|g; s|@PERIOD@|$PERIOD|g; s|@WINDOW@|$WINDOW|g; s|@DELAY@|$DELAY|g; s|@STAKING_HEIGHT@|$STAKING_HEIGHT|g; s|@ROSTER_HEIGHT@|$ROSTER_HEIGHT|g; s|@ACTIVATION_HEIGHT@|$ACTIVATION_HEIGHT|g; s|@FNU1@|$FNU1_HEIGHT|g; s|@FNU2@|$FNU2_HEIGHT|g; s|@FNU3@|$FNU3_HEIGHT|g; s|@FNU4@|$FNU4_HEIGHT|g" \
    "$HERE/withdraw0.toml.in" > "$OUT/node0.toml"
  if [ $WIN = 1 ]; then
    # The pid goes through a file, not a `$(...)` capture, because the node would inherit the pipe and
    # hold it open for the whole run; see run.sh.
    powershell -NoProfile -Command "(Start-Process -FilePath '$(cygpath -w "$ZEBRAD")' -ArgumentList '-c','$(cygpath -w "$OUT/node0.toml")','start' -WorkingDirectory '$(cygpath -w "$ROOT")' -RedirectStandardOutput '$(cygpath -w "$OUT/node0.log")' -RedirectStandardError '$(cygpath -w "$OUT/node0.err")' -PassThru).Id | Set-Content -Encoding ascii '$(cygpath -w "$OUT/node0.pid")'" >/dev/null 2>&1 </dev/null
    PID=$(tr -dc '0-9' < "$OUT/node0.pid")
    [ -n "$PID" ] || { echo "the node did not start; see $OUT/node0.err"; exit 2; }
  else
    (cd "$ROOT" && "$ZEBRAD" -c "$OUT/node0.toml" start > "$OUT/node0.log" 2> "$OUT/node0.err") & PID=$!
  fi
  echo "node pid=$PID"
}

mkdir -p "$OUT"; rm -rf "$OUT/state0"; rm -f "$OUT"/node0.log "$OUT"/node0.err "$OUT"/node0.pid "$OUT"/samples.txt
start_node
until FIN0=$(logs | sed -n 's/.* event=finalizer\.address .* address=\(zfinv1[A-Za-z0-9_-]*\).*/\1/p' | head -1) && [ -n "$FIN0" ]; do sleep 1; done
say "finalizer ${FIN0:0:24}..."

#-- 2. fund: two faucet notes, so the two bonds can be created back to back without waiting for change
until funds && [ -n "$F_ADDR" ]; do sleep 1; done
rpc generate '[4]' 60 >/dev/null
for i in 1 2; do say "faucet $i: $(rpc requestfaucetdonation "[{\"address\":\"$F_ADDR\"}]" | jq -c '.result // .error')"; done
until funds; [ "$F_NOTES" -ge 2 ] || [ "$(tip)" -ge $((STAKING_HEIGHT - 4)) ]; do sleep 0.5; done
say "funded: $F_NOTES notes, spendable $F_SPEND, tip $(tip)"
[ "$F_SPEND" -ge $((L_ZATS + S_ZATS + 1000000)) ] || bail "the wallet holds $F_SPEND spendable zats by height $(tip), too little for both bonds"

#-- 3. bonds, in the first staking day, before the roster height
wait_tip $((STAKING_HEIGHT - 1))
create() { # name amount; sets KEY and the create height
  for try in 1 2 3 4 5 6; do
    action "$(jq -cn --arg f "$FIN0" --argjson a "$2" '{CreateNewDelegationBond:{amount_zats:$a,target_finalizer:$f}}')"
    [ -z "$A_ERR" ] && break
    note "create $1 attempt $try: $A_ERR"; [ "$(tip)" -lt $((ROSTER_HEIGHT - 3)) ] || break; sleep 0.5
  done
  [ -z "$A_ERR" ] || bail "bond $1 was refused: $A_ERR"
  KEY=$A_KEY
}
create L $L_ZATS; L_KEY=$KEY
create S $S_ZATS; S_KEY=$KEY
say "bonds submitted: L ${L_KEY:0:12}.. S ${S_KEY:0:12}.. at tip $(tip)"
until [ "$(bond_field "$L_KEY" last_action_height)" != x ] && [ "$(bond_field "$S_KEY" last_action_height)" != x ]; do
  [ "$(tip)" -le $((ROSTER_HEIGHT + 5)) ] || bail "the bonds were not mined by height $(tip), past the roster height $ROSTER_HEIGHT"; sleep 0.3
done
L_C=$(bond_field "$L_KEY" last_action_height); S_C=$(bond_field "$S_KEY" last_action_height)
for c in "$L_C" "$S_C"; do
  [ "$c" -ge "$STAKING_HEIGHT" ] && [ "$c" -le "$ROSTER_HEIGHT" ] && in_day "$c" || fail "a bond was mined at $c, outside the first staking day [$STAKING_HEIGHT,$ROSTER_HEIGHT]"
done
ok "bonds mined at L=$L_C S=$S_C, before the roster height $ROSTER_HEIGHT"
[ "$FAIL" = 0 ] || bail "the roster would be empty or short"

#-- 4. retarget S to the finalizer nobody runs, at the first staking day height at least DELAY after its create
RMIN=$(first_day_height_from $((S_C + DELAY)))
say "retarget S no earlier than $RMIN"
wait_tip $((RMIN - 1))
for try in 1 2 3 4 5 6; do
  action "$(jq -cn --arg k "$S_KEY" --arg f "$PHANTOM" '{RetargetDelegationBond:{bond_key:$k,target_finalizer:$f}}')"
  [ -z "$A_ERR" ] && break
  note "retarget attempt $try: $A_ERR"; sleep 0.5
done
[ -z "$A_ERR" ] || bail "the retarget was refused: $A_ERR"
RT_TXID=$A_TXID
until RM=$(rpc getrawtransaction "[\"$RT_TXID\",1]" | jq -r '.result.height // empty' 2>/dev/null) && [ -n "$RM" ]; do [ "$(tip)" -le $((RMIN + WINDOW + PERIOD)) ] || bail "the retarget was not mined by height $(tip)"; sleep 0.3; done
if [ "$RM" -ge $((S_C + DELAY)) ]; then ok "S retargeted at $RM, at least $DELAY after its create at $S_C"; else fail "S retargeted at $RM, before create+delay $((S_C + DELAY))"; fi
in_day "$RM" || note "the retarget was mined at $RM, outside a staking day"
sleep 0.5
[ "$(bond_field "$S_KEY" last_action_height)" = "$RM" ] && ok "the node counts the retarget at $RM as the bond's last action" || fail "getbondinfo last_action_height for S is $(bond_field "$S_KEY" last_action_height), not the retarget height $RM"
[ "$(bond_field "$S_KEY" status)" = 0 ] || fail "S is not active after the retarget"
say "roster: $(rpc get_tfl_roster_zats | jq -c '.result // .error' | cut -c1-300)"

#-- 5a. a withdrawal before the delay has passed must be refused
refuse() { # label. An accepted request becomes the real withdrawal, and the check of its mined height decides.
  action "$(withdraw_json)"
  if [ -n "$A_ERR" ]; then ok "withdraw refused $1 (tip $(tip)): $(echo "$A_ERR" | cut -c1-160)"; return 0; fi
  note "withdraw accepted $1 (txid $A_TXID, tip $(tip)); its mined height is checked below"; ACCEPTED_EARLY=1; return 1
}
ACCEPTED_EARLY=0
if [ "$(tip)" -lt $((RM + DELAY - 12)) ]; then refuse "before the delay, at height $(tip) < $((RM + DELAY))"; else note "too late to test the delay refusal"; fi
[ "$(bond_field "$S_KEY" status)" = 0 ] || [ "$ACCEPTED_EARLY" = 1 ] || fail "S changed status after a refused withdrawal"
[ "$(rpc getrawmempool | jq -r '.result|length' 2>/dev/null)" = 0 ] || [ "$ACCEPTED_EARLY" = 1 ] || fail "a refused withdrawal is in the mempool"

#-- 5b. past the delay but outside a staking day
GAP=$((RM + DELAY))
if [ "$ACCEPTED_EARLY" = 0 ] && ! in_day "$GAP" && [ $(( PERIOD - GAP % PERIOD )) -gt 8 ]; then
  wait_tip $((GAP - 1))
  refuse "past the delay but outside a staking day, at height $(tip)" || true
else
  note "no outside-the-day test: the first height after the delay is $GAP"
fi

#-- 5c. the first legal height
if [ "$ACCEPTED_EARLY" = 0 ]; then
  UMIN=$(first_day_height_from $((RM + DELAY)))
  say "withdraw S no earlier than $UMIN"
  wait_tip $((UMIN - 2))
  until funds; [ "$F_COMM" = 0 ] && [ "$F_PEND" = 0 ]; do sleep 0.3; done
  BASE_TOTAL=$F_TOTAL
  for try in 1 2 3 4 5 6; do
    action "$(withdraw_json)"
    [ -z "$A_ERR" ] && break
    case "$A_ERR" in *"unknown variant"*) fail "the RPC does not know the action $WITHDRAW_ACTION; set WITHDRAW_ACTION"; break;; esac
    note "withdraw attempt $try: $A_ERR"; sleep 0.5
  done
fi
[ -z "$A_ERR" ] || bail "the withdrawal was refused at the first legal height: $A_ERR"
W_TXID=$A_TXID
until U=$(rpc getrawtransaction "[\"$W_TXID\",1]" | jq -r '.result.height // empty' 2>/dev/null) && [ -n "$U" ]; do [ "$(tip)" -le $((RM + DELAY + PERIOD + WINDOW)) ] || bail "the withdrawal was not mined by height $(tip)"; sleep 0.3; done
S_AMT=$(bond_field "$S_KEY" amount); S_ST=$(bond_field "$S_KEY" status)
if [ "$U" -ge $((RM + DELAY)) ] && in_day "$U"; then ok "withdrawal mined at U=$U: staking day, at least $DELAY after the retarget at $RM"; else fail "withdrawal mined at U=$U, which is not a staking day height >= $((RM + DELAY))"; fi
[ "$S_ST" = 1 ] && ok "S is Unbonding (1) at U" || fail "S has status $S_ST right after its withdrawal, expected 1"
[ "$(bond_field "$L_KEY" status)" = 0 ] && ok "L is still Active (0)" || fail "L has status $(bond_field "$L_KEY" status)"
[ -n "${BASE_TOTAL:-}" ] || { funds; BASE_TOTAL=$F_TOTAL; }
say "withdrawal U=$U, S holds $S_AMT; wallet total before release $BASE_TOTAL"

#-- 6. watch until S is Withdrawn
FIN_AT_U=$(fin); say "finalized height at U: $FIN_AT_U; BFT activates at $ACTIVATION_HEIGHT"
until [ "$(bond_field "$S_KEY" status)" = 2 ]; do
  observe
  [ $(date +%s) -lt $((DEADLINE - 16)) ] || bail "S was not Withdrawn by height $(tip) (final $(fin)): no release within the time cap"
done
t=$(tip); observe
until [ "$(tip)" -ge $((t + 4)) ]; do observe; sleep 0.2; done
observe

#-- 7. R, from the chain: the block whose ironwood pool grows by the payout, found between the last sample that said 1 and the first that said 2
LO=$(awk -v u="$U" '$4==1 && $1>=u {if ($1>m) m=$1} END{print m+0}' "$OUT/samples.txt")
HI=$(awk '$4==2 {print $3; exit}' "$OUT/samples.txt")
[ "$LO" -ge "$U" ] || LO=$U
[ "$S_AMT" -gt 0 ] 2>/dev/null || bail "getbondinfo gave no amount for S ($S_AMT)"
R=
for h in $(seq $((LO + 1)) "$HI"); do
  d=$(rpc getblock "[\"$h\",1]" | jq -r '[.result.valuePools[]? | select(.id=="ironwood") | .valueDeltaZat][0] // 0' 2>/dev/null)
  case "$d" in ''|*[!0-9-]*) d=0;; esac
  if [ "$d" -ge $((S_AMT / 2)) ] 2>/dev/null; then R=$h; D_R=$d; break; fi
done
[ -n "$R" ] || bail "no block in ($LO,$HI] moved a payout into the Ironwood pool"
say "release R=$R (ironwood pool delta $D_R); samples bracket it in ($LO,$HI]"
D_PREV=$(rpc getblock "[\"$((R - 1))\",1]" | jq -r '[.result.valuePools[]? | select(.id=="ironwood") | .valueDeltaZat][0] // 0')
D_U=$(rpc getblock "[\"$U\",1]" | jq -r '[.result.valuePools[]? | select(.id=="ironwood") | .valueDeltaZat][0] // 0')
[ "$D_PREV" -lt $((S_AMT / 2)) ] && [ "$D_U" -lt $((S_AMT / 2)) ] && ok "the Ironwood pool did not grow by the payout at U ($D_U) or R-1 ($D_PREV)" || fail "the Ironwood pool grew early: delta at U=$D_U, at R-1=$D_PREV"

# R is U + PERIOD, or the first block after that whose chain has finalized past U.
[ "$R" -ge $((U + PERIOD)) ] && ok "R=$R is at least one staking period ($PERIOD) after U=$U" || fail "R=$R is earlier than U + PERIOD = $((U + PERIOD))"
# None of the earlier candidates may have had the chain finalized past U.
R_FIRST=$(awk -v u="$U" -v p="$PERIOD" -v r="$R" '
  {t1[NR]=$1; f[NR]=$2; t2[NR]=$3}
  END{
    bad=0; proven=0; weak="none";
    for (h=u+p; h<r; h++) {
      for (i=1;i<=NR;i++) if (t2[i] <= h-1 && f[i] >= u+1) { bad=h; break }
      if (bad) break }
    for (i=1;i<=NR;i++) if (t2[i] <= r-1 && f[i] >= u+1) proven=1
    for (i=1;i<=NR;i++) if (t1[i] >= r-1) { weak=f[i]; break }
    print bad, proven, weak }' "$OUT/samples.txt")
set -- $R_FIRST; BAD=$1; PROVEN=$2; WEAK=$3
[ "$BAD" = 0 ] && ok "no height from U+$PERIOD to R-1 had the chain finalized past U" || fail "height $BAD was a candidate release (a period after U=$U, finalized past it) but R=$R"
if [ "$PROVEN" = 1 ]; then ok "the chain had finalized past U ($((U + 1))) by R-1"
elif [ "$WEAK" != none ] && [ "$WEAK" -lt $((U + 1)) ]; then fail "R=$R released with the finalized height at $WEAK, below U+1=$((U + 1))"
else note "finality at R-1 was not sampled before R; the first sample at or after it had finalized height $WEAK"; fi
# Status.
SBAD=$(awk -v r="$R" -v u="$U" '$1>=u && (($4==1 && $1>=r) || ($4==2 && $3<r)) {n++} END{print n+0}' "$OUT/samples.txt")
[ "$SBAD" = 0 ] && ok "S read Unbonding (1) in every sample before R and Withdrawn (2) in every sample from R" || fail "$SBAD samples had S in the wrong status around R=$R"
# The wallet.
WBAD=$(awk -v r="$R" -v b="$BASE_TOTAL" '$3<r && $5!=b {n++} END{print n+0}' "$OUT/samples.txt")
[ "$WBAD" = 0 ] && ok "the wallet's total stayed at $BASE_TOTAL until R" || fail "$WBAD samples before R showed a wallet total other than $BASE_TOTAL"
GAIN_LINE=$(awk -v b="$BASE_TOTAL" '$5>b {print $1, $3, $5-b; exit}' "$OUT/samples.txt")
if [ -n "$GAIN_LINE" ]; then
  set -- $GAIN_LINE; GT1=$1; GT2=$2; GAIN=$3
  [ "$GT2" -ge "$R" ] && ok "the wallet gained $GAIN zats first seen between tips $GT1 and $GT2, not before R" || fail "the wallet gained $GAIN zats at tip <= $GT2, before R=$R"
  [ "$GT1" -le $((R + 3)) ] || fail "the wallet saw the payout only from tip $GT1, more than 3 blocks after R=$R"
  [ "$GAIN" -ge $((S_AMT / 2)) ] && [ "$GAIN" -le $((S_AMT * 3 / 2)) ] || fail "the wallet gained $GAIN zats; S held $S_AMT"
  [ "$GAIN" -ge $((D_R * 9 / 10)) ] && [ "$GAIN" -le $((D_R * 11 / 10)) ] && ok "the wallet's gain $GAIN matches the Ironwood pool's growth $D_R at R" || fail "the wallet's gain $GAIN differs from the Ironwood pool's growth $D_R at R"
else
  fail "the wallet never gained the payout; total stayed $BASE_TOTAL"
fi

#-- 8. spend the released note: send everything the wallet can, which is more than it held before R, so the note must be an input
until funds; [ "$F_COMM" = 0 ] && [ "$F_PEND" = 0 ] && [ "$F_TOTAL" -gt "$BASE_TOTAL" ]; do
  [ $(date +%s) -lt $((DEADLINE - 12)) ] || { fail "the released note never became spendable (spendable $F_SPEND, pending $F_PEND, total $F_TOTAL)"; verdict; exit 1; }
  sleep 0.4
done
if [ "$F_MAXSEND" -gt "$BASE_TOTAL" ]; then
  r=$(rpc wallet_basic_send "[$F_MAXSEND,\"$F_ADDR\"]" 40)
  SEND_TXID=$(echo "$r" | jq -r '.result.txid // empty' 2>/dev/null)
  if [ -z "$SEND_TXID" ]; then fail "the spend of $F_MAXSEND zats was refused: $(echo "$r" | jq -c '.error // .')"
  else
    until SH=$(rpc getrawtransaction "[\"$SEND_TXID\",1]" | jq -r '.result.height // empty' 2>/dev/null) && [ -n "$SH" ]; do
      [ $(date +%s) -lt $((DEADLINE - 4)) ] || { fail "the spend $SEND_TXID was not mined in time"; break; }; sleep 0.3
    done
    [ -z "${SH:-}" ] || ok "the spend of $F_MAXSEND zats (more than the $BASE_TOTAL held before R) was mined at $SH, so the node and wallet agree on the released note"
  fi
else
  fail "max_send_zats $F_MAXSEND does not exceed the $BASE_TOTAL held before R, so the released note is not spendable"
fi

verdict
exit $FAIL
