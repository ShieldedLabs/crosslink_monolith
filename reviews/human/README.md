# Human reviews

Review batches live in `<github-username>/<UTC-time>-<commit>-<session>-<range>-<digest>.toml`.
The property catalogue defines what can be reviewed. Each judgement covers one of
intent, ZIP alignment, a named formal statement or a named correspondence claim.
A reviewer can disagree, ask a question, give a custom answer, say they are unsure
or skip. Skipping does not replace an earlier judgement. Counts show distinct
humans with current substantive judgements. Disagreement counts as coverage.
Uncertainty and skipped questions do not confer coverage.

The agent begins by asking for review style, breadth or topic, aspects and a question
count or time budget. It offers to resume saved drafts. It waits for those choices
before starting questions. The Human reviews page provides a prompt you can copy into
your coding agent.

From `dev`, start the chosen agent-guided session with committed review inputs.

```sh
python3 -B formal/tools/human_review.py start --reviewer YOUR_GITHUB_USERNAME --mode overview --count 5
python3 -B formal/tools/human_review.py resume
python3 -B formal/tools/human_review.py next SESSION
python3 -B formal/tools/human_review.py answer SESSION --verdict unsure --note 'Need to inspect the quorum assumptions'
python3 -B formal/tools/human_review.py checkpoint SESSION
python3 -B formal/tools/human_review.py finalize SESSION
```

`checkpoint` shows the new answers awaiting confirmation. After the human confirms
that batch, repeat with `--confirm` to create an immutable review file. The active
draft keeps the full answer history and resumes at the next question. The CLI
recommends a checkpoint after five unrecorded answers. The agent can use a different
cadence when the reviewer requests it. It validates, commits and pushes only the
confirmed batch to `dev`, then updates the site and reports its status and link.
The CLI itself never commits, pushes or deploys.

`finalize` shows only the remaining unrecorded answers. After confirmation,
`finalize --confirm` records that remainder and closes the session. If every answer
was already checkpointed, it closes without creating an empty file. Repeating a
checkpoint with no new answers creates no duplicate file. After a file is written,
a retry can recover the same batch if the draft save was interrupted. A partial or
conflicting existing file is preserved and reported for investigation.

Drafts resume from `~/.cache/crosslink-review/`, independently of Git. Finalized
records are append-only. Re-review in a new session and retain the old record.
Agents must never invent human confirmation or infer general approval from a
single scenario answer. An agent can help write a judgement, but the human owns it.
GitHub usernames identify the stated reviewer. Git commit provenance and the
maintainer importing a guest review provide attribution, not automatic identity
verification by this tool.

Use `--help` for `deep`, `scatter`, `gaps`, `stale` and `disagreements` modes,
`--topic` and `--aspect`. `scatter` saves its seed and exact selection. `overview`
rotates categories and prefers selected high-level outcomes. These are selection
heuristics, not guarantees of formal coverage. Each question should include an
Other textbox, unsure and skip choices. The agent uses `--answer` to preserve the
actual response and `--note` for the confirmed rationale. Published notes and
responses are public. Handle sensitive findings through a private reporting route
before writing them into Git.

```sh
python3 -B formal/tools/human_review.py check
python3 -B formal/tools/human_review.py export
PYTHONPATH=formal/tools python3 -B -m unittest formal/tools/test_human_review.py
```

## Freshness and history

A judgement pins a full monolith commit, the book subtree tree and its review unit
fingerprint. Intent includes the requirement, assumptions and named prerequisite
contracts. ZIP review additionally covers the named clause. Specification review
follows referenced operators through TLA+ imports. Correspondence review additionally
covers the exact claim, model, configurations, named inspected files and formal
statements. Whole inspected files are included to retain helper code around a probe.
An imported definition change invalidates dependent statements, while independent
statements can remain current. Changes to a correspondence file leave intent and
specification credit intact. Unresolved imports, ambiguous symbols and unsupported
module instances require rechecking. A hash establishes unchanged recorded inputs,
not proof of semantic correctness or complete dependency discovery.

Correspondence fingerprints cover the catalogue's declared file scope. They do not
infer all Rust call-graph, build-system, library or compiler dependencies. Reviewers
must check that declared scope supports the specific claim, and expand it when
necessary. TLA+ standard modules are trusted checker dependencies. The tooling does
not independently re-verify human identity or interpret a free-text answer.

The dashboard uses the latest judgement per person and exact review unit. Repeated
reviews do not inflate counts. Individual statement and claim targets stay visible.
Earlier sessions remain available through their pinned Git links, including older
judgements on removed properties. A disagreement remains in history even when its
author subsequently revises their position. Another person's disagreement is never
superseded by someone else's agreement.

Historical records require an explicit decision source and can credit intent only.
An uncertain reconstruction receives no review credit. Other humans may challenge
historical decisions just as they may challenge new reviews.
