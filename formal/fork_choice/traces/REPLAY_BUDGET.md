# Bounded TLC replay budget

`replay.py` retains its 120-second TLC limit except for B3 or B4 replays with
at least 2,000 observations, which have a 600-second limit. Synthetic parked
regtest traces with 2,029 observations hit the former 120-second limit. B3
completed in 316 and 334 seconds; B4 completed in 344 and 369 seconds. Each
completed with TLC's no-error marker, a private Java temporary directory and
one worker. The outer verifier subprocess limit remains 1,800 seconds.

The longer limit does **not** truncate the trace, sample observations, change
`B3.cfg` or `B4.cfg`, alter invariants, accept counterexamples, or turn a
timeout into a pass. TLC still uses `-workers 1`; nonzero results and timeouts
propagate as failures. The focused synthetic budget tests cover both sides
of the threshold, the unaltered generated observation count, nonzero results and
timeout propagation. Replaying a long trace consumes more time, not stronger
proof premises. Preserve and review the verifier's local failure output;
never commit captured traces or generated TLC models.
