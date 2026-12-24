# Standalone verification (not the 43 registered suites)

From a clean checkout, with TLC on `PATH` (for example, prepend the local
`tlaplus` package's `bin/` directory):

```sh
python3 -B formal/tools/run_standalone.py --group admission
python3 -B formal/tools/run_standalone.py --group wallet_views --group p108
python3 -B formal/tools/run_standalone.py --all
```

Exactly one of `--all` or one or more distinct `--group` selections is required.
Groups are `admission`, `rotation`, `recovery_progress`, `moving_target`,
`recovery_safety`, `wallet_views`, `performance` and `p108`. The commands
follow the respective directory READMEs: admission also requires `rustc` for
the checked selection projection. Wallet views includes the two draft TLC
scripts, the separate proposed WL4 comparison, trace-reader tests and the
synthetic authored-call check; performance
runs its Python unit tests; P-108 runs **only its Python unit tests**, not the
Rust/Cargo, model-build or runtime-replay checks. The runner never calls
`verify.py` or updates any of the 43 property reports.

Each subprocess runs serially with a fresh `TMPDIR` and `JAVA_TOOL_OPTIONS`
pointing `java.io.tmpdir` there. It removes inherited `_JAVA_OPTIONS` and
`JDK_JAVA_OPTIONS` for these subprocesses so they cannot override isolation.
This prevents independent TLC runs from racing on `/tmp/Naturals.tla`.
`formal/reports/standalone.json` records the exact clean checkout HEAD and
input fingerprint, ordered commands, exit codes, log paths, completion,
stability and aggregate pass status. Local logs are in the ignored
`zebra-crosslink/target/formal-standalone-logs/`. These files are not publication
artifacts. Failures do not suppress later independent checks; the runner
returns the first failing subprocess's exit code (124 for timeout, 127 for
launch error). A changed or dirty source never yields a passing report.

Successful bounded models establish neither production correspondence nor
selected liveness, freshness or rate policies. Check the individual logs and
model premises before interpreting outcomes; run the registered suites
separately where appropriate.
