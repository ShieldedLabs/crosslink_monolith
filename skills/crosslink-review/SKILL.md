---
name: crosslink-review
description: Guide a human through independent reviews of Crosslink properties, ZIP alignment, formal specifications and implementation correspondence. Record their answers and review freshness using the Crosslink review CLI.
---

This file defines the complete review workflow, including session setup, questioning,
saving answers and publication. When invoked through its URL, read it before beginning
the review. Use an existing Crosslink monolith checkout or clone
`https://github.com/ShieldedLabs/crosslink_monolith.git` if needed.

Work from the Crosslink monolith repository on `dev`. Read `reviews/human/README.md` and run
`python3 -B formal/tools/human_review.py --help` for the current CLI. This skill also works
in agent harnesses that can run Python and Git.

Identify the reviewer by their GitHub username. Use `gh api user --jq .login` when available
and confirm a different identity if the human is reviewing on someone else's account.
Fetch `origin/dev`, inspect local changes and incorporate remote updates without overwriting
any work. Keep the exact reviewed commit in the session. Use `dev` throughout the review.
Preserve all unrelated edits and stage only the review files when publishing.

Begin every invocation by asking the human to choose the session before creating a draft
or presenting a property question. Offer a short set of multiple-choice questions with
custom answers. Ask whether they want a broad overview, a deep dive into a property or
topic, a random sample, or a focus on gaps, stale reviews or disagreements. Ask which
aspects they want to examine (intent, ZIP, specification, correspondence, or a mixture),
and how many questions or how much time they have. For a deep dive, ask for the topic.
If they give a time budget, propose a question count and explain that they can stop early.
Use preferences already supplied in the invocation, and ask only for the missing choices.
Offer "suggest a session" when they want guidance. Wait for their answer before starting.
When drafts exist, also offer to resume one or start a new session. Preserve saved answers.

Translate the human's choices into a short session. `overview` covers high-level outcomes
across categories. `deep` follows a property or topic into its assumptions, prerequisites,
formal statements and evidence. `scatter` selects a reproducible random sample. `gaps`,
`stale` and `disagreements` target the corresponding review needs. Offer a modest default
of five questions as an option in the opening choices. The reviewer can stop
at any point. There are no mandatory review counts or approval thresholds.

For example, start with

```sh
python3 -B formal/tools/human_review.py start --reviewer GITHUB_USERNAME --mode overview --count 5 --aspect mixed
```

Use the returned session ID with `next`, `answer`, `resume` and `finalize` as described
by their `--help`. Resume an existing draft when requested. Let the CLI select and
fingerprint units. Keep a person's response associated with the exact question and
review aspect they examined.

Always pass explicit aspect flags matching the human's choices. Use `--aspect mixed`
for all four aspects, or repeat `--aspect` for a chosen subset. Review breadth and
review aspect are separate choices. A broad overview can include ZIP, specification
and correspondence questions. Before presenting the first question, inspect the selected
units and tell the human the actual aspect distribution and question count. If a chosen
aspect is unavailable for the topic or the count is too small to include every requested
aspect, explain that limitation. Never silently substitute intent-only review.

If setup was wrong, preserve all answered questions under their original aspect and
revision. Correct only the remaining selection using the CLI when possible. Do not
relabel an intent answer as specification or correspondence approval. If the original
revision cannot support a corrected selection, retain the draft and explain the
remaining-session option without requiring the reviewer to answer completed questions again.
Use `replan SESSION --count REMAINING --aspect ...` to preview the correction and
repeat with `--confirm` to apply the agreed scope. Report the corrected distribution.
Prefer this recovery over asking the reviewer to discard valid completed answers.

For a generic prompt (empty question ID), pin the actual scenario and ordered choices
before showing them. Run `present SESSION --prompt TEXT --option FIRST --option SECOND`
through the review CLI. Repeat `--option` for additional substantive choices. The CLI adds
Other, unsure and skip. Use the returned question verbatim, in order, including on resume.
For an existing question ID use its saved text and choices directly. Save the selected
answer text with `--answer`. If the CLI reports a blocked unit, explain the changed inputs
and offer to replan or preserve the draft.

Present one question at a time. Explain the scenario with ordinary technical language,
using a small ASCII diagram or Pythonic translation when helpful. Property identifiers
help locate source material, but the human should never need to remember their meanings.
Always present substantive multiple-choice answers, an **Other** option accepting custom
text, **I'm unsure**, and **Skip**. Make source links and optional deeper explanations
available. Keep other reviewers' answers and the agent's recommendation hidden until the
human has formed an independent judgement. Afterward, show relevant disagreements and
explain why an answer differs from the existing requirement without steering the reviewer
towards agreement.

Review four aspects independently. Intent asks what the protocol should do. ZIP alignment
compares the requirement with the relevant ZIP passage. Specification review examines
named formal statements, assumptions and supporting definitions using a passing example
and a closely related failing example. Correspondence review examines a named claim and
follows its formal check to the production code, observation probes and tests. Read the
actual material for the aspect under review. A high-level scenario answer grants only
the intent coverage it examined. Approval of a derived statement does not approve its
prerequisites. Passing machine checks do not establish human review.

Record the human's answer faithfully. Keep custom answers verbatim and confirm any
interpretation before assigning a verdict. Record uncertainty as uncertainty. Skips earn
no substantive coverage. A disagreement is useful evidence and remains visible until
explicitly resolved. Do not infer a human's answer from silence or an agent's reasoning.
Historical intent reviews require explicit previous human decisions and their provenance.
Ambiguous historical conversations receive no review credit.

Drafts preserve progress between turns. Before finalizing, show a concise summary of
answers, scope, unresolved questions and the reviewed revision. Ask the human to confirm
that this accurately records their judgements. Then use the CLI's finalization command.
Publishing a review does not approve protocol changes or authorize implementing a
suggested fix. Keep sensitive findings out of public review records and offer private
reporting when needed. Review notes and identities may appear on the public Rules site.

At the start, explain that answers are saved locally after each response and that you
will offer to publish every five answers, or sooner on request. Include the public
[human review page](https://shieldedlabs.github.io/crosslink_fv_human_reviews/#human-reviews).
For a short session, publish at its end. Count unsure and skip responses towards the
interval, while keeping their coverage treatment unchanged. Explain that the reviewer
can change this interval or keep the session local.

After five new answers, show the batch summary and ask the human to confirm its accuracy
and publication. Use `checkpoint SESSION` to preview the batch, then repeat with
`--confirm` only after confirmation. This records the batch without closing the draft.
Continue with the same session after publishing. A later checkpoint or finalization must
include only answers that have not already been recorded.

Before committing, inspect the index and working tree. Commit only this reviewer's new
confirmed session files. Do not include another person's changes or unrelated staged
files. Fetch and merge remote dev without force pushes or history rewriting. If publication
conflicts with concurrent work, preserve the draft and records and explain the blocker.
Validate review records, push dev, and verify the remote commit before reporting success.

Clone or update the
[Pages repository](https://github.com/ShieldedLabs/crosslink_fv_human_reviews) when accessible.
Refresh that checkout with `python3 -B tools/refresh.py /path/to/crosslink_monolith --revision COMMIT`,
using the exact pushed monolith revision,
preserving retained machine reports. Commit only the generated site changes, incorporate
concurrent publishing changes, push its `main` and check the deployment. When a ChatGPT
mirror is maintained, publish the same generated HTML through the Sites workflow.
Avoid publishing unrelated changes in either repository.

After every batch, say how many answers are saved locally, confirmed in Git, and visible
on the site. While deployment is pending, say that it is pending. On success, give the
commit and [human review page](https://shieldedlabs.github.io/crosslink_fv_human_reviews/#human-reviews).
If push or deployment access is unavailable, keep the records, report exactly what
succeeded and what remains pending, and continue the local review. Never claim that a
local answer is already on the site.

If `dev` advances, preserve the original reviewed revision and let the freshness checker
identify affected parts. Incorporate new remote changes through a normal merge when
needed, validate records, and push only when publishing is authorized. Never force-push
or rewrite previous reviews. Re-review creates a new session. Report the commit and site
deployment result after publication, including anything that remains stale or unresolved.
