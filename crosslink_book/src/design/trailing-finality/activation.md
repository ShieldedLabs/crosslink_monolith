<a id="section-8"></a>

## 8. BOOTSTRAP AND ACTIVATION

The BFT chain has no external genesis. It is started deterministically by every node from PoW state alone; nothing about genesis is received from the network or agreed by a separate process.

<details>
<summary><strong>Other details</strong>: why this section exists</summary>

This section records how, since the safety argument otherwise lives only in code.

</details>

### Heights

`h0` (`BOOTSTRAP_STAKING_HEIGHT`): The first PoW block that may carry a staking action, and the start of the first enabled staking day. Any staking action in a block below `h0` is invalid. `h0` must be a multiple of `STAKING_PERIOD`, so that it opens a staking day on the calendar (which is anchored at genesis).

`h1` (`BOOTSTRAP_ROSTER_HEIGHT`): The first PoW block after the staking window beginning at `3 * STAKING_PERIOD` has closed. Its staking state supplies the roster that votes on BFT height 0, so every bond from that complete window counts.

`h2` (`BOOTSTRAP_ACTIVATION_HEIGHT`): The PoW height halfway through the period beginning at `3 * STAKING_PERIOD`. At this height a node walks back, finalizes `h1`, and starts BFT. Every PoW block at or below `h2` must carry a nil fat pointer; the first non-nil pointer can appear only above `h2`.

`h0` <= `h1`, and `h2` - `h1` > `MAX_BLOCK_REORG_HEIGHT`.

At activation every block in [0, `h1`] becomes de facto finalized.

<details>
<summary><strong>Implementation detail</strong>: heights as implemented</summary>

`BOOTSTRAP_STAKING_HEIGHT = 2 * STAKING_PERIOD` (call it `h0`)

`BOOTSTRAP_ROSTER_HEIGHT = 3 * STAKING_PERIOD + STAKING_DAY_WINDOW` (call it `h1`)

`BOOTSTRAP_ACTIVATION_HEIGHT = 7 * STAKING_PERIOD / 2` (call it `h2`)

There is a compile-time assertion that `h0` is a multiple of the period, `h0 <= h1`, and `h2` - `h1` > `MAX_BLOCK_REORG_HEIGHT`.

</details>

<details>
<summary><strong>Rationale</strong>: safety argument</summary>

By the time any node reaches `h2`, block `h1` is below the reorg limit and therefore identical on every chain a node could be following. So every node computes the same roster from `h1`, constructs the same BFT genesis, and the Tendermint requirement that all finalizers share one view of the roster (section 6) holds from the first round without any coordination.

This is the bootstrap instance of the general rule in section 16: the roster is a pure function of finalized PoW state, and the finality in question here is reorg-depth finality rather than BFT finality.

</details>

<details>
<summary><strong>Other details</strong>: relation to the three-height plan in the notes, and BFT genesis</summary>

The rewards notes describe three heights: `H1` (staking transactions activate), `H2` (roster is determined), `H3` (first block that may point at a certificate), with `H2` and `H3` fixed in one governance decision and `H2` perhaps `H3` minus 100,000. The code's `h0`, `h1`, `h2` are the notes' `H1`, `H2`, `H3`. [TBC: confirm whether the half-day gap between `h1` and `h2` is a development value versus the ~100,000 blocks suggested for mainnet.]

Whether BFT genesis should point at the PoW genesis or at `h1` remains open.

</details>
