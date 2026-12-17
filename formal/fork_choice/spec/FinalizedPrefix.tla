------------------------- MODULE FinalizedPrefix -------------------------
EXTENDS Naturals, Sequences

\* FC-S001 · Trailing Finality, rule F1
\*
\* For one node at one instant, list the blocks on its best chain in
\* order, ending at the tip. Identify each block by its hash. Include
\* the finalized history, even if it has moved out of memory.
\*
\* Once the node has a local finalized block, that exact block must be
\* on this chain. The tip itself counts. A sibling at the same height
\* does not. This condition says nothing about which fork should win.

FinalizedPrefix(bestChain, fin) ==
    \E i \in 1..Len(bestChain) : bestChain[i] = fin
=========================================================================
