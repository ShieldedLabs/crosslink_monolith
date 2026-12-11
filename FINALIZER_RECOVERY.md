# Recovering a finalizer

What to do when a finalizer node has lost data, or an import meant to rebuild it did not work.
Each case starts from what the node logs.

## Run each finalizer key in one place

Every guard against signing a height twice relies on one rule: a finalizer key signs from one
node, with one WAL (the record of every height and round the key signed). Two nodes with one
key, or one key resumed with another node's WAL, can sign two values at a height, and a
finalizer can be slashed for that. Nothing in the node can catch it (`ASSUME_ONE_WAL_PER_KEY`
in `tenderlink/src/lib.rs`).

The WAL is a file in the seed's directory, `tenderlink.wal`. It is not secret, but it belongs
to the key: deleting or rebuilding the state, as a resync does, keeps it, and the node refuses to
open it for any other key.

- Stop the old node before you start another with its seed. The seed's lock refuses a second
  node on the same machine; nothing can refuse one on another machine.
- To move a node, move its seed and `tenderlink.wal` together, and never start the old one
  again.
- To rebuild a node as itself, use `import-chain --keep-identity` (see
  [CHAIN_PREFIX.md](CHAIN_PREFIX.md)). It runs on the seed and its WAL in place.
- Never delete `tenderlink.wal` to make a node sign: that is how a key signs a height twice.

## The node lost chain data but kept its WAL

The node's WAL reaches a height its chain no longer does, as after its state was deleted to
resync. It signs nothing at a height it holds no WAL record of, up to its WAL's highest height,
and logs that height at start:

```text
BFT: up to BFT height N, which its WAL or an import reaches, this node signs nothing at a height it holds no WAL record of
```

It follows the others there, and signs again once its chain passes height N. To get there:

1. **Connect to other operators whose nodes hold TFCs above height N.** Any peer holding
   decided TFCs can serve them, not only finalizers. Add their addresses to
   `state.network_initial_peers` and restart.
2. **Check that the node is fetching.** Its decided BFT height should climb toward N.
3. **If no peer holds TFCs above N**, the node cannot pass N by itself. On a network where it is
   the only finalizer, nothing is decided until it does, so the operator has to step in. Do not
   delete the WAL to make it sign: that is how a key signs a height twice.

## An import did not work

`import-chain` logs how the file went, and with `--exit` its status says so: 0 if every
instruction did what the file expects, 1 if not or the file could not be read, 2 for a usage
error. Up to the last TFC the file loads, the node signs nothing at a height it holds no WAL
record of (`import-chain: up to BFT height N, the last TFC the file loads, ...`). If the file
stops short of N, the node waits there as in the case above.

1. **Read the errors.** `chain import: done ...; K of M instructions did not do what the file
   expects` is followed by the first 20 that did not, each with its index and why. `could not read`, `is not a test format
   file` and `the node has no tip after 60s` mean the file never loaded at all.
2. **Check the file.** Was it written by `export-chain` from a node you trust, and by a release
   that reads the same format as this one? `export-chain` prints what it wrote, including TFCs
   written with their certificate only. If the file was cut short, `--height H` imports a
   shorter prefix that ends below the damage.
3. **Get a different dataset.** Export again from another node, or from the same node at
   another height.
4. **Load from peers instead.** Start the node normally with `state.network_initial_peers` set
   to nodes that hold the chain, and let it sync. `import-chain --connect` keeps the configured
   peers while the file loads, so the node can also fetch what the file lacks.
