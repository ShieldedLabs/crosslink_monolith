# Conditional receive service

`Admission.tla` checks the separate premise that an honest offer reaches a
queue. `Service.tla` starts later: two peers already have retained records in
the runtime receive carry. Each has two FIFO classes with depth two. The
target is second in either peer 1's nonbulk or bulk class. Busy records may
refill any serviced class, but cannot overtake its FIFO head. Peer selection
rotates after each processed record; a peer alternates its nonbulk and bulk
classes when both have work. TLC explores both starting peer positions, both
starting class preferences per peer, optional busy refills, and gaps of zero,
one or two synthetic time units between service turns.

Under these premises, the target is processed within eight completed receive
services, hence within 16 synthetic time units **if** successive completed
services are at most two units apart. This is a conservative bound for the
modeled two-peer, two-class, depth-two queue. `ServiceIdle.cfg` allows a
scheduled opportunity to pass without receive service (for example, because
other work exhausts the tick budget). It finds a counterexample to service
within eight scheduled opportunities; the completed-service count is then
smaller than eight. No wall-clock duration is assigned to a synthetic unit.

The Rust receive loop in `tenderlink/src/engine/runtime.rs` rotates its peer
cursor, alternates its two pending classes per peer, pops FIFO heads, and
limits work by `max_receive_per_tick` (default 32). Cached payload completions
consume that same budget. Class 0 includes statuses, hellos, and other nonbulk
records; class 1 contains bulk records. The model's depth two is synthetic:
the default transport BFT consumer inbox is bounded by 8,192 messages and
64 MiB globally, and 1,024 messages and 8 MiB per peer. The runtime carry
uses those same count and byte limits, with class reservations and whole-tail
evictions. STP's default receive ring has 4,096 slots. None of these limits
establishes a bound on admission, retained eligibility, continuous processing,
or time between receive turns. A record can be rejected or evicted before the
modeled service interval; a processed record can fail validation or have no
current semantic use. These are separate obligations.

Run `python3 -B formal/consensus/admission/check.py` from the repository root.
