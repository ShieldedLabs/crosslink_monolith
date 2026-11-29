#!/bin/sh
# One bounded, serial Apalache obligation. Never starts or contacts a server.
# Usage: sh detail_refinement_check.sh OUTDIR ARTIFACT NEXT INV [SECONDS] [ENCODING]
set -eu
if [ "$#" -lt 4 ] || [ "$#" -gt 6 ]; then
  echo 'usage: OUTDIR ARTIFACT NEXT INV [SECONDS=420] [ENCODING=oopsla19]' >&2
  exit 2
fi
out=$1
artifact=$2
next=$3
inv=$4
seconds=${5:-420}
encoding=${6:-oopsla19}
case "$seconds" in ''|*[!0-9]*) echo 'seconds must be an integer' >&2; exit 2;; esac
if [ "$seconds" -gt 590 ] || [ "$seconds" -lt 1 ]; then echo 'seconds must be 1..590' >&2; exit 2; fi
if [ -e "$out" ]; then echo "refusing existing run directory: $out" >&2; exit 2; fi
if [ ! -f "$artifact" ]; then echo "missing artifact: $artifact" >&2; exit 2; fi
mkdir -p "$out"
export JAVA_HOME=/usr/lib/jvm/java-25-openjdk
export PATH="$JAVA_HOME/bin:$PATH"
export JVM_ARGS='-Xmx3g -XX:ActiveProcessorCount=2'
export TMPDIR=/var/tmp
A=/home/sam/.quint/apalache-dist-0.62.4/apalache/bin/apalache-mc
LOCK=/home/sam/.cache/serenum_release/memory-perf.lock
{
  date -u +%FT%TZ
  printf 'JVM_ARGS=%s\nJAVA_HOME=%s\nTMPDIR=%s\n' "$JVM_ARGS" "$JAVA_HOME" "$TMPDIR"
  sha256sum "$artifact" "$A" "$JAVA_HOME/bin/java"
  set +e
  set -x
  flock -s -w120 "$LOCK" python3 -c '
import resource, subprocess, sys, time
start = time.monotonic()
result = subprocess.run(sys.argv[1:], check=False)
usage = resource.getrusage(resource.RUSAGE_CHILDREN)
print("CHILD_MAX_RSS_KIB=" + str(usage.ru_maxrss), flush=True)
print("CHILD_WALL_SECONDS=" + str(time.monotonic() - start), flush=True)
sys.exit(result.returncode)
' timeout -k10s "${seconds}s" "$A" \
    --out-dir="$out/diagnostics" --run-dir="$out/raw" check \
    --init=optimizedInit --next="$next" --inv="$inv" --length=1 \
    --no-deadlock --smt-encoding="$encoding" "$artifact"
  rc=$?
  set +x
  printf 'SHELL_EXIT=%s\n' "$rc"
  date -u +%FT%TZ
  exit "$rc"
} > "$out/console.log" 2>&1
