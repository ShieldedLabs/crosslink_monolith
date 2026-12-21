--------------------------- MODULE RoundProgress ----------------------------
EXTENDS Naturals

\* # Catching up to one other finalizer
\*
\* The source stays at one round, at the same height and on the same roster.
\* The receiver is active, has no decision, and can process the source's evidence.
\* Both stay online. No other peer is required.
\*
\* ## Service assumptions
\* Time advances. A pending packet eventually leaves the only slot, by processing
\* or loss. If an opportunity keeps recurring, eventually someone takes it.
\* Each step may fail any finite number of times. The five opportunities are
\* learning fresh status, getting a request through, serving it, delivering a
\* complete frame, and processing that frame in the consensus engine.
\* The clock needs weak fairness. A request may be possible only intermittently
\* because its lease expires, so the service actions need strong fairness.
VARIABLE round
CONSTANT Target

\* ## Pass condition under those assumptions
\* Whenever we are behind, eventually we get at least as far as the source.
\* This gives no wall-clock bound and says nothing about following a moving target.
CatchesUp == (round < Target) ~> (round >= Target)
=============================================================================
