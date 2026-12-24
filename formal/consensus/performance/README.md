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

Work records have `type` in `submitted`, `notified`, `included`, `finalized`,
plus nonempty `id` and `t_ns`. IDs are unique within a file. Submission
precedes the other stages; inclusion precedes finality. Notification may
occur on either side of inclusion. Unfinished stages at `end` are reported
as outstanding with age from the preceding stage, rather than dropped from
the denominator or treated as zero duration. Throughput uses event counts
divided by the entire observation window. Backlog counts outstanding
inclusion and finality work at the end and peaks after each record.

Recovery records are `reconnected`, `safe_voting`, and `converged`, at most
once each. Both latter events require reconnection, but may occur in either
order: catch-up does not establish safe signing, nor vice versa. Missing
milestones after reconnection are right-censored at `end`, with outstanding
ages reported separately. An absent reconnection has no recovery denominator.
A `resource` record
has `node`, cumulative `cpu_ns`, `rx_bytes`, `tx_bytes`, and instantaneous
`rss_bytes`, all nonnegative integers. Counter deltas span each node's first
and last sample; RSS reports the largest sample. A single sample therefore
has zero counter delta, not an inferred window total.

The checked-in example is **synthetic**, hand-authored with toy IDs, arbitrary
small counters and no captured traffic, logs, identities or private traces;
its `synthetic: true` declaration is not a privacy check for other inputs.
It tests ingestion arithmetic only.
No suitable public local fixture in this checkout carries these timestamped
work and resource events. These numbers are not Crosslink observations or
production estimates. Reorganizations, halts, retries, message classes,
uncertainty bounds, and multi-window comparisons need a subsequent format
extension before they can be measured honestly.
