# Chain prefix files

A node's finalized database commits blocks and cannot take them back. A chain prefix file is
how a node goes back anyway, and how a chain state gets carried to other tools and nodes. It
holds the node's chain from genesis to some height, and the decided BFT blocks that go with it.
Exporting writes the file; importing loads it into a fresh state through the node's normal
admission paths (#241).

The file is ordinary `.zeccltf` test format (`zebra-crosslink/src/test_format.rs`):

- `SET_PARAMS` with the network's Crosslink parameters;
- `LOAD_POW` for every PoW block from genesis to the height, in the Zcash wire encoding;
- `LOAD_POS` for each decided BFT block: the block, the fat pointer that decided it, and the
  proposer's chunk signatures with the valid round they cover. These are what a node needs to
  re-serve the decided proposal to a lagging finalizer, and what it checks when it loads one.

Because the file is plain test format, it can be:

- read without a node: `viz_gui` can view it, and `CRATE_REMOVAL.md` describes reading it
  client-side;
- converted to another node's storage by anything that can read those three instructions;
- extended with scenario instructions. That is how a network oddity is replayed in context:
  export the chain just before the oddity, append `RECV_POW`, `BFT_RECV_*` and the other
  delivery and expectation instructions that reproduce what happened, and import or run the
  file.

## Exporting

From a stopped node, reading its state directory:

    zebrad -c node.toml export-chain prefix.zeccltf [--height H] [--bft CUTOFF] [--cache-dir DIR]

This opens the state the way `start` does, so the non-finalized backup is restored and
validated. The prefix therefore reaches the best tip, not just the finalized database, which
ends at `fin`.

From a running node, over RPC:

    {"method": "export_chain_prefix", "params": [H, "cited"]}

Both parameters are optional. The node writes the file into `chain_prefixes/` under its state
cache directory, names it for its tip and cutoff, and returns the path, tip, block counts and
size. Callers cannot choose the path.

The GUI's "Serialize chains" writes the whole best chain in the same format, with
`--bft supported`.

### Which BFT blocks

`--bft` picks the decided BFT blocks that go with PoW heights `0..=H`:

| cutoff | keeps |
| --- | --- |
| `cited` (default) | up to the newest BFT block that a PoW block in the prefix cites: the BFT chain as the PoW chain sees it |
| `supported` | every decided BFT block whose snapshot is in the prefix: all a node holding exactly these PoW blocks could validate |
| `none` | no BFT blocks |
| `N` | the first `N` BFT blocks; any whose snapshot is not in the prefix go last and are refused on import |

Each BFT block is placed as early as a live node could have decided it. That is directly after
the PoW block that is its newest carried header, or after its snapshot when those headers lie on
a branch the prefix does not hold. In every case it comes before the first PoW block that cites
it.

That rule puts BFT genesis on a chain-bootstrapped network ahead of the activation height, at
which a live node derives it. A node importing the file therefore stores the file's genesis
before it would derive the same block itself, and the two cannot race.

Database format 32 stores each decision's proposal signatures with the valid round they were
made in, which is part of what they sign, and peers that advertise it send that round with each
decision they serve; the exporter writes a stored round as it is. A re-proposal stored by
format 31 has its round read back from its signatures and written into its row the first time
the node starts on format 32. A row still without one keeps the signatures but not the round,
and the exporter reads it back from the signatures. It tries the
certificate's signers as the proposer, under the vote namespaces the height can have (with or
without FeaturenetUpgrade2's strict quorum, and with or without the slashfork schedule, which BFT
did not apply before #420), for each round below the decided round, and keeps the valid round
that verifies. At round 0 there is nothing to try. A proposer who re-proposed a locked value
need not have signed the certificate, so when no signer verifies, the exporter tries every key
staked at the parent decision's snapshot, which holds the height's roster and so its proposer.
If nothing verifies even then, it is written with its certificate only, and the export logs a
warning. A decision the node holds without signatures is written with its certificate only too,
without a warning. The export ends by counting the TFCs decided after round 0 that carry their
proposal signatures and those that carry only their certificate, both kinds included.

A node importing the file admits a TFC that carries only its certificate on that certificate: a
quorum of the height's active roster, with the roster's stake checked, and a proposer for its
round that is a member of that active roster holding stake. That is stricter than a TFC fetched
from a peer, which is admitted on its certificate without the proposer check. Its proposal is
not checked, since nothing signed it, and the rebuilt node cannot re-serve that proposal to
peers still deciding its height.

## Importing

    zebrad -c node.toml import-chain prefix.zeccltf --seed-file SEED [--cache-dir DIR] [--height H] [--trusted] [--keep-identity] [--connect] [--exit]

This builds a new state and runs a node on it. The configured state is never touched. By default
the new state goes beside the configured one, named for the file, as in
`<cache_dir>-import-prefix`. `--cache-dir` picks another directory. The command refuses any
directory that already holds anything. The RPC cookie is written into the new directory too, so
the configured node's RPC clients keep theirs.

The rest of the config applies as written, ports included. Stop the configured node first, or
give the import a config with other ports.

Once the node has a tip, the file is loaded through the test format's instruction reader:

- PoW blocks go through the same ingest queue `submitblock` uses. That means header and PoW,
  body, the crosslink fat-pointer gate, the proof/signature/script checks, then contextual
  validation and commit.
- BFT blocks are validated as proposals and stored as tenderlink decisions.

The state comes out as a node following that chain would have built it: staking, rosters and
`fin` advance by the live rules. The node keeps running afterwards. The log ends with
`chain import: done`, followed by either `all as the file expects` or the instructions that
were not, and the best tip. An instruction that does not parse counts among those that were
not. Stop the node with Ctrl-C, not a hard kill: the blocks above `fin` reach disk on a graceful
shutdown.

`--exit` stops the node gracefully once the import is done, for scripts. The process exits with
status 0 if every instruction did what the file expects, and 1 if any did not, or if the file
could not be read or loaded.

The node is isolated while it loads, so only the file's blocks reach it: no PoW or BFT peers,
and no internal miner. `--connect` keeps the configured peers and miner instead, for example to
let the rebuilt node rejoin a network once the file is in.

`--height H` loads only the chain up to PoW height `H`, as `export-chain --height H` would have
written it: the file runs up to its first PoW block above `H`, and nothing after that point runs,
including scenario instructions appended to the file. Since each BFT block sits as early as a
live node could have decided it, what runs is what a node at `H` held. One export can so be
imported at any height below its tip.

The seed is kept outside the state, at `--seed-file`: an absolute path outside both state
directories, where nothing exists yet, so the import never overwrites a seed. By default the
import is a new node, and the seed written there, and with it the node's wallet and default
finalizer key, is generated fresh. That is right for a second node built from a file: one to
replay or investigate on beside the original. The seed does not set the node's network
identity: as for any node, that comes from `state.network_identity_seed_string`, or is new at
each start without it.

To rebuild a node as itself, as in a rollback, pass `--keep-identity` and no `--seed-file`.
The import runs on the configured node's seed in place, so the rebuilt node has the same wallet
and finalizer key, and nothing is copied. It refuses while the configured node is running, which
holds the seed locked, because two nodes with one seed vote as the same finalizer. Stop the
configured node first. A seed still in the legacy place inside the state must be migrated first
(`zebrad migrate-seed`).

The key's signing history comes with it: the rebuilt node runs on the configured node's
tenderlink WAL, `tenderlink.wal` in the seed's directory, the record of every height and round
its key signed. So it never signs a height and round its key already signed with another value,
which a finalizer can be slashed for. The WAL keeps only its
last 64 heights, and an import starts tenderlink far below them, so tenderlink also signs nothing
below the highest height in its WAL at a height it holds no record of. It follows the others
there, and fetches the decided TFCs up to that height from any peer that holds them. A
configured node last run by a release that kept the WAL in its state has those records moved
into `tenderlink.wal` first, read from its state without moving its database, under the
previous major format if that is where it lies. A height the two places hold different records
for is one the rebuilt node signs nothing at. `--keep-identity` refuses if there is no WAL file
and the state cannot be read for one: with no WAL, what its key signed is unknown.

Every import also holds tenderlink back from the heights the file decides. Before the node
starts, the import reads the file and finds the last TFC it loads, after any `--height` cut. Up
to that height, tenderlink signs nothing at a height it holds no WAL record of, as if its WAL
reached there. So it never decides a TFC of its own that races the one the file is about to
load. Above that height it signs as usual. At a height where the node holds a WAL record, as
one carried by `--keep-identity` can be, it resumes from the record instead, under the lock the
record holds, as after any restart. If the file fails to load part of the way up, the
node follows the others up to that height; a lone finalizer with no peers waits there for its
operator. [FINALIZER_RECOVERY.md](FINALIZER_RECOVERY.md) says what to do then.

`--trusted` skips only the proof, signature and script checks (`verify_expensive`) for the
file's PoW blocks. Everything else above still runs. Use it for files from a node you trust,
typically your own export. The saving grows with the shielded transactions a chain holds. A
600-block regtest chain of mostly coinbase blocks loaded in 75 s fully verified and in 67 s
trusted, in a debug build, with identical results: same tip, `fin` and roster.

### Parameters

The node imports under its own consensus parameters, which are fixed per network and change
with network upgrades. The file's `SET_PARAMS` records the Crosslink parameters it was exported
under, for diagnosis. If they differ from the node's, that one instruction is reported as not
as the file expects and the import carries on. Whether the blocks are accepted depends only on
the node's own rules for their heights.

## Limits

- **Only the canonical chain.** The database holds one best chain, so side branches, arrival
  order and timing are not in the file. Append them as scenario instructions when they matter.
- **`supported` and `N` can include BFT blocks no PoW block in the prefix cites.** A node
  importing them holds decisions that the PoW chain has not yet acknowledged. That is the
  intent, but it is a different state from a node stopped at height `H` under `cited`.
