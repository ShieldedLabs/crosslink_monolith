#!/bin/bash
# Full flat proofs with the GPU kernels against the CPU-only proof of the same batch.
#
#   proofs.sh ENGINE FIXTURE WORKDIR OUT.tsv SIGNATURES FIRST_HEIGHT HEIGHTS [check]
#
# For each height: one fixture, one CROSSLINK_NO_GPU=1 proof, then four GPU
# configurations. Every run is judged on its own: exit status, a proof file written by
# that run, byte equality with the CPU proof, verification of both in separate
# processes, and the kernels its own trace reports. With `check`, the GPU runs also set
# CROSSLINK_GPU_CHECK=1 and the row records the prover's own plane comparison.
# Timings are not recorded: trace mode waits on every GPU step.
set -u
engine=$1 fixture=$2 work=$3 out=$4 n=$5 first=$6 heights=$7 check=${8:-}
mkdir -p "$work"
if [ -s "$out" ]; then echo "refusing to append to an existing $out" >&2; exit 2; fi
bad=0
[ -s "$out" ] || printf 'signatures\theight\tconfig\tprove_exit\tproof_bytes\tsame_as_cpu\tverify_gpu\tverify_cpu\tgpu_leaves\tgpu_parents\tgpu_ntt\tgpu_transpose\tgpu_first_rounds\tgpu_dense_rows\tplane_check\n' > "$out"
count() { grep -c "^$1" "$2" 2>/dev/null || true; }
h=$first
while [ "$h" -lt $((first + heights)) ]; do
  f="$work/$n-$h"
  rm -f "$f".*
  "$fixture" "$n" "$f.batch" "$f.public" "$h" > /dev/null 2>&1 || { echo "fixture failed n=$n h=$h" >&2; exit 1; }
  CROSSLINK_NO_GPU=1 "$engine" flat prove "$f.batch" "$f.cpu" > "$f.cpu.log" 2>&1
  cpu_exit=$?
  if [ $cpu_exit -ne 0 ] || [ ! -s "$f.cpu" ]; then echo "CPU proof failed n=$n h=$h" >&2; exit 1; fi
  if "$engine" flat verify "$f.public" "$f.cpu" > /dev/null 2>&1; then vcpu=ok; else vcpu=FAIL; fi
  for config in t1 t2 t4 t16forced; do
    p="$f.$config"
    rm -f "$p"
    case $config in
      t1) threads=1; extra="" ;;
      t2) threads=2; extra="" ;;
      t4) threads=4; extra="" ;;
      *) threads=16; extra="CROSSLINK_GPU_NTT=1 CROSSLINK_GPU_PLANES=0.5 CROSSLINK_GPU_DENSE=1" ;;
    esac
    [ -n "$check" ] && extra="$extra CROSSLINK_GPU_CHECK=1"
    env RAYON_NUM_THREADS=$threads CROSSLINK_POOL_THREADS=$threads CROSSLINK_GPU_TRACE=1 $extra \
      "$engine" flat prove "$f.batch" "$p" > "$p.trace" 2>&1
    pe=$?
    bytes=0; same=NO; vgpu=FAIL
    if [ -s "$p" ]; then
      bytes=$(wc -c < "$p" | tr -d ' ')
      cmp -s "$p" "$f.cpu" && same=yes
      "$engine" flat verify "$f.public" "$p" > /dev/null 2>&1 && vgpu=ok
    fi
    pc=-
    if [ -n "$check" ]; then
      pc=$(grep "^check: .* planes with differing" "$p.trace" | tr '\n' ';' | sed 's/check: //g')
      [ -z "$pc" ] && pc=none
    fi
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$n" "$h" "$config" "$pe" "$bytes" "$same" "$vgpu" "$vcpu" \
      "$(count 'gpu leaves:' "$p.trace")" "$(count 'gpu parents:' "$p.trace")" "$(count 'gpu ntt:' "$p.trace")" \
      "$(count 'gpu transpose:' "$p.trace")" "$(count 'gpu first rounds: [0-9]' "$p.trace")" "$(count 'gpu dense rows:' "$p.trace")" "$pc" >> "$out"
    l=$(count 'gpu leaves:' "$p.trace"); pa=$(count 'gpu parents:' "$p.trace"); nt=$(count 'gpu ntt:' "$p.trace")
    tr=$(count 'gpu transpose:' "$p.trace"); fr=$(count 'gpu first rounds: [0-9]' "$p.trace"); dr=$(count 'gpu dense rows:' "$p.trace")
    if [ "$pe" -ne 0 ] || [ "$same" != yes ] || [ "$vgpu" != ok ] || [ "$vcpu" != ok ] ||
       [ "$l" -eq 0 ] || [ "$pa" -eq 0 ] || [ "$nt" -eq 0 ] || [ "$tr" -eq 0 ] || [ "$fr" -eq 0 ] || [ "$dr" -eq 0 ]; then
      echo "bad row: n=$n h=$h $config" >&2; bad=$((bad + 1))
    fi
    if [ -n "$check" ]; then
      case "$pc" in "0 planes with differing sums, 0 planes with differing pairs;") ;; *) echo "plane check: n=$n h=$h $config: $pc" >&2; bad=$((bad + 1));; esac
    fi
    # Keep the traces of the first height only; proofs are large.
    rm -f "$p"; [ "$h" -ne "$first" ] && rm -f "$p.trace"
  done
  rm -f "$f.batch" "$f.cpu"
  h=$((h + 1))
done
if [ "$bad" -gt 0 ]; then echo "$bad bad rows" >&2; exit 1; fi
