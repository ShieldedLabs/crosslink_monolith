# Crosslink verification

Start with the [property registry](properties.toml). Find the `[[property]]` you care about.
Its `[property.human_review]` section points to the formal statements that define success.

## Two human reviews

### 1. Does the specification express the intended behaviour?

Open **one file**, the `spec` named under `[property.human_review]`. Read the operators in
`statements` and their supporting `definitions`. Keep proof scripts, example policies and
test harnesses in separate files.

Before reading the proof or running tests, pick a case that must pass and a similar one that
must fail. Check both by hand against the formal statements. For a sorting algorithm, for
example, sortedness alone would accept an implementation that always returns an empty list.
Requiring the output to be a permutation of the input also preserves multiplicities.

### 2. Does the implementation evidence support the claim?

Use `[property.correspondence]` to trace the connection from the reviewed statements to the
implementation. Check what the model assumes, which statements the tools actually evaluate,
how the inputs and observations map to real code, and what the evidence leaves open.

A successful automated run leaves both human reviews open. Revisit the relevant review when
the intent, assumptions, specification or implementation changes.

## Register a property

Add a `[[property]]` entry with a unique ID, title, category, directory, requirement,
assumptions, proof scope and limitations. Put its three subsections before the next property.

- **`[property.human_review]`** names one `spec` relative to the property directory.
  List the pass conditions in `statements` and all supporting names in `definitions`.
  Use an empty definitions list if the statement stands alone.
- **`[property.correspondence]`** maps artifact labels to concrete review questions.
- **`[property.artifacts]`** maps those labels and other evidence to files. Artifact paths
  and the property directory are relative to the repository root.

The runner currently locates TLA+ operators whose declaration starts in column one with the
name, any parameters and `==` on the same line. It checks names and paths, while TLC checks
the TLA+ itself. When adding a new language, provide a declaration locator for it.

Registering a property does not add executable checks. Wire those into the runner and document
the supported commands, prerequisites and timings in the property's guide.

## Run locally

From the repository root, run the configured advisory checks with Python 3.11 or newer.

```sh
python3 -B formal/tools/verify.py
```

The runner checks prerequisites before creating a run directory. It lists missing or
unusable tools together and exits with status 2 on a setup failure, even in advisory mode.
To check setup alone, use `--check-prerequisites`. Add `--tier fast` to check only the
prerequisites for that tier.

The runner continues independent checks after failures. By default it reports failed checks
without failing the command. Use `--strict` for a nonzero exit on a failed check. Invalid
registry entries and runner errors always fail. No CI workflow runs the suite.

The runner prints each check's result and timing, then saves the latest run in
`formal/reports/results.json`. Its `output` field points to the run directory containing
the individual logs, traces and a copy of the results. Git ignores these generated files.

Times include process startup, compilation and waits for real timeouts. Compare runs on
similar hardware with similar cache states.
