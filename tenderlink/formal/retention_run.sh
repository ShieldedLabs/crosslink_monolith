#!/bin/sh
# Reproduce only the scoped retention checks; no Rust/network or shared-file edits.
set -eu
cd "$(dirname "$0")"
Q=${QUINT:-./node_modules/.bin/quint}
MODE=${1:-test}
case "$MODE" in
  test)
    for f in retention retention_tests retention_pool retention_callbacks; do
      echo "TYPECHECK $f"; "$Q" typecheck "$f.qnt"
    done
    for pair in 'retention_tests retention_tests' 'retention_tests retention_generation_control' \
      'retention_tests retention_fence_control' 'retention_pool retention_body_pool' \
      'retention_pool retention_cert_pool' 'retention_pool retention_unreserved_control' \
      'retention_callbacks retention_callback_ok' 'retention_callbacks retention_callback_generation_control' \
      'retention_callbacks retention_callback_height_control' 'retention_callbacks retention_callback_fence_control'; do
      set -- $pair
      echo "TEST $1 --main $2"
      "$Q" test "$1.qnt" --main "$2" --max-samples 1 --seed 1 --verbosity 1
    done
    ;;
  prove)
    export JAVA_HOME=${JAVA_HOME:-/usr/lib/jvm/java-25-openjdk}
    export PATH="$JAVA_HOME/bin:$PATH" TMPDIR=${TMPDIR:-/var/tmp}
    export JAVA_TOOL_OPTIONS='-Xmx4g -XX:ActiveProcessorCount=2'
    for pair in 'retention_pool retention_body_pool' 'retention_pool retention_cert_pool' \
      'retention_callbacks retention_callback_ok'; do
      set -- $pair
      echo "PROVE $1 --main $2"
      flock -s -w 120 /home/sam/.cache/serenum_release/memory-perf.lock timeout 600 \
        "$Q" verify "$1.qnt" --main "$2" --inductive-invariant inductive \
        --invariant safety --server-endpoint localhost:8915 --verbosity 2
    done
    ;;
  sample)
    flock -s -w 120 /home/sam/.cache/serenum_release/memory-perf.lock timeout 600 \
      "$Q" run retention.qnt --main retention_ok --invariant inductive \
      --max-samples 10000 --max-steps 150 --n-threads 2 --seed 2811 --verbosity 1
    ;;
  *) echo 'usage: sh retention_run.sh test|prove|sample' >&2; exit 2 ;;
esac
