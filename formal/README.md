# Crosslink verification

Start with the [property registry](properties.toml). Each `[[property]]` records one intended
behaviour, its assumptions, the scope of the evidence and the files an engineer must review.
Follow the property's `Guide` link in the local report for setup, checks and measurements.

## Required human review

A model checker can establish that a model satisfies a formula even when the formula expresses
the wrong requirement. An engineer who understands the intended behaviour **must check every
file in `[property.human_review]`** before relying on the results.

1. Read the requirement and assumptions. Write down one behaviour that must pass and a
   closely related one that must fail. Include any boundary where the answer changes.
2. Open each listed file and answer its review question. Walk both behaviours through the
   definitions. Check whether the model can actually reach the failure and whether the
   configuration enables the intended check.
3. Compare the events in the spec with what the implementation can observe. Identify any
   proxy measurements and decide which claims they support.
4. If the engineer and the model disagree, resolve the discrepancy and repeat the review.
   Revisit the affected files whenever the intent, assumptions or formalization change.

The dashboard reports automated results separately. A passing run leaves human review open.

## Register a property

Add a `[[property]]` entry with a unique ID, title, category, directory, requirement,
assumptions, proof scope and limitations. Put both subsections under that entry before the
next `[[property]]`.

- **`[property.human_review]`** maps each mandatory file to a concrete review question.
  Use a quoted path relative to the property directory. Include definitions, models and
  configurations whose interpretation could change the claim. Name the relevant operators
  and explain which mistakes a reviewer should look for.
- **`[property.artifacts]`** maps descriptive labels to supporting files, including the
  property guide, implementation and tests. These paths and the property directory are
  relative to the repository root.

The runner validates every entry, including the existence of each required file. Registering a
property does not add executable checks. Wire those into the runner and document the supported
commands, prerequisites and timings in the property guide.

## Run locally

From the repository root, run the configured advisory checks with Python 3.11 or newer.

```sh
python3 -B formal/tools/verify.py
```

The runner continues independent checks after failures. By default it reports failed checks
without failing the command. Use `--strict` for a nonzero exit on a failed check. Invalid
registry entries and runner errors always fail. No CI workflow runs the suite.

Open `formal/reports/index.html` for the review questions, file links, logs and timings.
The runner saves the latest results in `formal/reports/results.json`. Rebuild the HTML with
`python3 -B formal/tools/report.py`. Keep the referenced run directory in place to preserve
the evidence links. Git ignores the local report and run data.

Times include process startup, compilation and waits for real timeouts. They exclude report
rendering. Compare runs on similar hardware with similar cache states.
