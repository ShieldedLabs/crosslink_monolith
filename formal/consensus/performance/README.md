# Local measurement ingestion

Run from this directory with Python 3 and the standard library:

```sh
python3 -m unittest -v test_measure.py
python3 measure.py synthetic.jsonl
```

Input is UTF-8 JSON Lines. The first record is `start` with integer `t_ns`,
boolean `synthetic`, and nonempty `source`; the last is `end` with a later
`t_ns`. Timestamps are nondecreasing nanoseconds on **one monotonic clock**.
Equal timestamps retain file order. The explicit start and end bound every
rate and censoring age. Each file represents one observation window.

Transaction/work records have `type` in `submitted`, `notified`, `included`,
`reorged`, `finalized`, plus nonempty `id` and `t_ns`. Use opaque synthetic
IDs in fixtures. IDs are unique within a file; `included` may repeat only
following a `reorged` on the same ID. Submission precedes other stages,
inclusion precedes finality; `reorged` closes that inclusion attempt, not the
submission. Finality applies to the **current** inclusion only. Notification
can occur on either side of inclusion and is not a finality claim. The
submitted-to-included interval is to **first** inclusion; all inclusion
attempts enter included-to-finalized, with reorged attempts counted as
terminated rather than completed or outstanding.

Block observations are separate from transactions: `block_seen` carries a
unique opaque `id` and nonnegative `height`; `block_decided`, `block_fin`
(durable local fin) and `block_reorged` reference that ID. Different block
IDs may share a height on a fork. `block_fin` need not have a prior local
`block_decided` (for example, a verified recovery); fin without a decision
terminates the decision-wait interval. `block_reorged` terminates outstanding
intervals, and no later events for the old ID are accepted. Unseen blocks
cannot be inferred from this input. The `tip_gap` event carries `node` and
nonnegative `gap_blocks` measured externally at that instant; it is not
computed from observed block IDs. A single optional `halted` event marks a
reported safety halt, but does not ascribe a cause to outstanding work.

Unfinished intervals at `end` are right-censored with outstanding age, not
dropped or treated as zero-duration successes. Explicitly reorged work is
reported separately under `terminated_age_ns`. Backlogs count current
outstanding transaction inclusions, finalizations, block decisions and
block fin at end, their peak counts after each record, and age distributions
at end. These are different denominators: block counts can include forks,
not a canonical height range. Throughput is event count divided by the
**entire** observation window, including halts; repeated inclusions count
multiple events. A peak observed backlog or event rate is not a saturation
point or spare-capacity measurement.

Recovery records are `reconnected`, `safe_voting`, and `converged`, at most
once each. Both latter events require reconnection, but may occur in either
order: catch-up does not establish safe signing, nor vice versa. Missing
milestones after reconnection are right-censored at `end`, with outstanding
ages reported separately. An absent reconnection has no recovery denominator.
A `resource` record has `node`, cumulative process `cpu_ns`, `rx_bytes`,
`tx_bytes`, and instantaneous `rss_bytes`, all nonnegative integers. Counters
must be monotone **per node** across the file: split restarted processes into
separate windows. Counter deltas and per-second rates span each node's first
and last samples, **not** necessarily the full observation window;
`window_coverage_fraction` exposes the sampled span. One sample has zero
delta and no rate. `rss_bytes_peak` is only the maximum **sampled** RSS.

`traffic` records have `node`, `direction` (`tx` or `rx`), `class` (nonempty
message-class label), `outcome` (`sent` for tx, `accepted`/`rejected`/
`duplicate` for rx), boolean `retry`, and nonnegative `wire_bytes` and
`payload_bytes` (payload <= wire). Each record represents one message;
retry and outcome are classifications provided by the observer, never
guessed from bytes. Grouped traffic and directional totals sum **observed**
per-node wire bytes; `traffic_by_node` and `traffic_by_class` retain
independent directional totals. Summing rx and tx double-counts
inter-validator traffic and lacks coverage guarantees without complete
instrumentation. Transport
overhead is the observed difference between wire and payload sizes, not an
estimated TCP/IP multiplier. Cumulative resource rx/tx counters and traffic
events are alternate scopes, **not** additive.

`operation` records have `node`, nonempty `name`, `outcome`
(`accepted`/`rejected`/`duplicate`), `cache` (`hit`/`miss`/`bypass`), positive
`count` and nonnegative **instrumented** operation `cpu_ns`. Each record
accounts for that many identical classified operations and their aggregate
measured CPU, not a CPU estimate per signature. Operation CPU can overlap
process CPU, and operation counts need independent coverage evidence before
claiming worst-case cost. Cache misses and rejected work are never silently
excluded from the grouped sums. `events` counts event records (not the
`operation.count` units); it excludes `start` and `end`.

The checked-in example is **synthetic**, hand-authored with toy IDs, arbitrary
small counters and no captured traffic, logs, identities or private traces;
its `synthetic: true` declaration is not a privacy check for other inputs.
It tests ingestion arithmetic only.
No suitable public local fixture in this checkout carries these timestamped
work and resource events. These numbers are not Crosslink observations or
production estimates. Uncertainty bounds, workload and build provenance,
and multi-window comparisons need a subsequent format extension before they
can be measured honestly. In particular no benchmark target or steady-state
production guarantee is established here.
