# Tenderlink and STP: open work

Everything outstanding on the BFT engine (`tenderlink/src/engine.rs`, `tenderlink/src/engine/`) and its
transport (the `shielded_transport_pigeon` 6.0 crate, wrapped by `tenderlink/src/transport.rs`). Code is
named by symbol, because line numbers drift. `tenderlink/PROOF.md` states the engine's safety and
termination arguments, and `tenderlink/formal/README.md` what is checked of them.

| # | topic | state |
|---|---|---|
| 1 | Receive-side overload and backpressure | bounded inboxes shipped; the rest waits on a measurement |
| 2 | Validity (`Pass`/`Fail`), and a vote check that differs between nodes | open (#521, #315) |

## 1. Receive-side overload and backpressure

### What is in the tree

- **Bounded inboxes.** STP's receive ring holds 4,096 events (`TransportLimits::rings`); when it
  is full, STP drops the message and counts it (`ring_receive_dropped_full`). The wrapper's
  dispatcher drains the ring into one inbox per consumer, tenderlink's and `new_network`'s. Each
  inbox holds at most 8,192 messages and 64 MiB, and each peer's share of it 1,024 messages and
  8 MiB (`TransportLimits`), so a peer sending faster than its consumer drains loses its own
  messages, not other peers'. Drops are counted (`inbox_dropped_messages`). Both drops come
  after STP has ACKed the message, so the sender never learns it is overrunning the receiver.
- **Receive memory budgets.** STP refuses a packet, and withholds its ACK, when a connection's or
  the process's receive memory is exhausted. A full ring makes STP mark its ACKs with congestion
  experienced (CE), whichever peer filled it, and the sender cuts its rate as for any congestion
  event. The wrapper's inboxes give no such signal.
- **Bounded work per tick.** The runtime takes at most `max_receive_per_tick` (32) messages a tick,
  one peer at a time in rotation, and reads consensus messages only from a peer that has proved a key
  on the height's roster.
- **Evidence requests.** An unanswered request doubles that peer's retry delay, and a round start clears every delay (`Receiver::poll`).

### Decided

1. Transport receipt is not application acceptance. Do not delay an ACK until the application has
   consumed the message: one datagram carries several messages, there is no durable per-message
   handle, and STP withholds an ACK only when it refuses a packet for lack of memory, table or
   decoder room. A withheld ACK is not free: with data outstanding and no ACK progress for 2 s,
   the sender stops sending and sends only probes, which stops all three channels to that peer,
   BFT votes included. A peer expires 120 s after the later of its last ACK progress and its last
   authenticated packet.
2. Do not change `MAGIC2_APP_CROSSLINK`. The magic2 negotiation is a list, so offering `[V2, V1]`
   is the backwards-compatible route for a future STP-level change. The wrapper sets the list
   through `NetworkThreadOptions::application_protocols`: one ID, made from the network's magic by
   `application_id`.
3. Later and optional: STP reports per-message ACK and loss to the sender as a faster "maybe
   delivered" signal.
4. NewNet needs no new transport mechanism; it uses its existing request path on the Bulk and
   Control queues.

### Constraints on anything built here

- **The wrapper is where pressure is lost.** The dispatcher empties STP's ring into inboxes that
  drop silently, so a slow consumer never shows up as CE. The cheapest fix is to stop draining
  the ring while a consumer's inbox is near full, so the ring fills and STP sends CE.
- **Pressure is global at the ring and the remedy must be per peer.** The ring and its CE signal
  are shared by every connection. Throttling every peer because one floods punishes the honest
  ones.
- **Throttling consensus traffic can entrench the stall that caused it.** Dropping the vote that
  would resolve a height turns an overload into a hang. Keep a floor below which a peer is never
  throttled, and let votes outrank proposal bodies.
- **BFT has no priority over block sync.** STP gives each busy queue of a connection the same byte
  share. If priority matters, it needs a weighted queue in STP or a tighter Bulk budget in
  `new_network`.
- **Layering.** The wrapper's hub sits behind a `Mutex`, and a consumer takes its inbox with
  `mem::take` under it.
- **Send side.** Each (peer, channel) outbox is bounded by bytes and messages, and a message
  enters STP's send ring only when STP can take it at once. STP's send queues are sized from a
  latency target; `new_network` passes one second, with a 512 KiB floor and a 256 MiB ceiling.

### Failed signatures cost the sender nothing

A finalizer on the roster can send votes with junk signatures. None is stored, so each is verified in
full every time it arrives (one Ed25519 check, roughly 50 to 200 µs). A connection that has proved no
key costs one check for each hello it sends. The rotation between peers and the cap per tick bound
this work and keep honest peers served, but nothing counts a peer's failures or disconnects it.

The remedy charges failed signature checks to the sending peer and disconnects or throttles it past
a limit.

## 2. Validity: `Pass` and `Fail`

Issue #521 sets out Tendermint's rules, what each of its guarantees rests on, and how tenderlink
answers `valid()`. In short:

### What Tendermint needs from `valid()`

- **Agreement never reads it.** A rule that only turns a vote for a value into a nil vote, or makes
  a vote later, keeps agreement. A rule that releases a lock without a later 2f+1, or precommits a
  value without locking it, breaks it.
- **Termination needs every honest node to accept an honest proposer's value** within the round's
  timeouts after GST. Since Crosslink validity reads PoW blocks, that adds an assumption the paper
  does not need: every block validation reads reaches every honest node within a bound after GST,
  as the Gossip property says of messages. Fetching `MISSING_POW_BLOCKS` is what meets it.

### How tenderlink answers it

The host's closure answers `Pass` or `Fail` on its own thread (`engine/validator.rs`), with a
`TMStatusReason`. The engine keeps it as `Status::Valid` or `Status::Invalid`. Only `Valid` is final:
an `Invalid` body is asked about again on later ticks, because every reason but `None` names a cause
that may go away (`TMStatusReason::may_pass_later`). They are `NeedsBlock { hash }`, which the host
gives while it lacks a block validation reads (`needs_pow_block` in `new_network/bft.rs`) and which
drives `MISSING_POW_BLOCKS` fetching; `BftDropped`; `ValidatorUnreachable`; and
`GenesisNotDerivable`, before the bootstrap genesis can be derived.

Lines 22 and 28 prevote nil on an `Invalid`, except while the first answer about a body is still
awaited. Lines 36 and 49 wait for `Valid`, so a node that prevoted nil for want of the block still
precommits and decides once it arrives. The host parks a decision on a `Fail` that may pass later,
since the next roster is the stake at the snapshot.

### Open

- **Wait rather than prevote nil.** The paper's nearest model of a `Fail` that may pass later is a
  proposal not yet received: the node waits at line 22 or 28, and the propose timeout prevotes nil if the
  proposal never comes. Tenderlink prevotes nil at once, so a block arriving just after its proposal
  costs that node's prevote. Waiting keeps agreement; its effect on decision time is unmeasured.
- **Line 49's `valid(v)`** follows from line 36 with at most f faulty, since 2f+1 precommits include
  f+1 honest nodes that checked it. Dropping it saves little: the host still parks the decision until
  the snapshot block arrives.
- **A vote check that differs between nodes (#315).** Whether a snapshot is on a node's best chain
  differs between honest nodes, so it cannot be part of validity. The engine asks it separately,
  before each prevote and precommit for a value (`Sink::votes_for`). That keeps agreement but not
  termination. A node locked on `v` whose snapshot leaves its best chain votes nil for the rest of
  the height and can move its lock only to a value the other nodes alone carry past two thirds. Once
  its stake plus the stake of silent nodes reaches one third, the height cannot decide while the
  snapshot stays off its best chain.
