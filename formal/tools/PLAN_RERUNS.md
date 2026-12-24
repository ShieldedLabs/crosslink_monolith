# Selected formal reruns (local planning only)

From a **clean checkout** on the intended revision:

```sh
python3 -B formal/tools/plan_reruns.py --show-source
python3 -B formal/tools/plan_reruns.py --source-head <40-char-HEAD> --source-digest <64-char-digest>
```

Paste the two values printed by `--show-source`; the planner refuses a different
checkout or changed inputs. Use `--summary-only` for baseline counts without
commands (`valid`, `missing`, `failed`, `stale`, `invalid`). These are exclusive
categories; detailed per-report reasons retain all concurrent problems. Use
`--json` for structured output, `--tier fast`
for a fast-tier report set, or `--reports-dir formal/reports/<directory>` to
inspect a separate report set **within this checkout's reports tree**. The
planner prints serial `verify.py --property ... --tier ... --strict` commands;
it does not run them, check tools, create reports or claim a passing baseline.
After rerunning, use `python3 -B formal/tools/check_reports.py` to check the
complete local `all` report set against the current checkout.

Every missing, failed, malformed, wrong-tier, unstable, dirty, wrong-revision or
wrong-digest report is selected, using the catalogue and verifier's planned
check rows via `check_reports.py`. Executable ZIP-rule dependents are selected
transitively, including derived suites with `depends_on`. Review-only
`prerequisites` and `review_with` links do not cause executable reruns. A
changed fingerprint has no reliable per-file dependency map, so **every**
report with that fingerprint mismatch is stale: a previous revision's full
baseline cannot be promoted by planning against a new checkout. Symlinked
reports and paths outside `formal/reports` are rejected rather than read.

The plan does not judge mathematical correctness, complete the human reviews,
or certify reports from another checkout. Recheck results and logs after
running; toolchain and prerequisite failures remain separate from model failures.
