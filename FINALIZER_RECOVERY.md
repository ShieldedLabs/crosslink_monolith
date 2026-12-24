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

A node that starts with slash fork rules other than the ones its records were signed under moves
those records out of the WAL into `tenderlink.aside`, in the same directory. That file belongs to
the key as the WAL does: it is how the node knows to sign nothing at those heights if the rules
are ever changed back.

- Stop the old node before you start another with its seed. The seed's lock refuses a second
  node on the same machine; nothing can refuse one on another machine.
- To move a node, move its seed, `tenderlink.wal` and, where there is one, `tenderlink.aside`
  together, and never start the old one again.
- To rebuild a node as itself, use `import-chain --keep-identity` (see
  [CHAIN_PREFIX.md](CHAIN_PREFIX.md)). It runs on the seed and its WAL in place.
- Never delete `tenderlink.wal` or `tenderlink.aside` to make a node sign, and never put back an
  older copy of either: that is how a key signs a height twice.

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

## A height stalls and will not recover by waiting

This section is a draft. The tools it calls for do not exist, and issue #546 tracks them. Until
they do, it says how to judge a stall and what to agree on before anyone touches a node.

A finalizer that precommits a proposal is locked on it: at that BFT height it votes for nothing
else, in every later round, unless 2/3 of the stake prevote something else. A height stalls for
good when finalizers holding more than 1/3 of the stake are locked on a proposal the rest will
not vote for. No proposal can then reach 2/3.

Getting out means some of the locked finalizers drop their lock and vote for another proposal.
That is the one thing the rule in "Run each finalizer key in one place" forbids. So it is done
by the operators together and in public, never by one operator, and never to make one node sign.

### Is it this kind of stall?

Check each of these before anything else. Most stalls are one of the first three and need no
intervention.

1. **Has the height decided?** Ask every operator and look on any node for a TFC at the
   stalled height. If one exists, this section does not apply: fetch it, as in "The node lost
   chain data but kept its WAL".
2. **Is enough stake online?** Nothing is decided while finalizers holding more than 1/3 of
   the stake are offline. Bring them back.
3. **Is the network still partitioned?** Wait for it to heal, then give the height several more
   rounds.
4. **Are the same finalizers voting for the same proposal round after round, short of 2/3,
   while the rest vote for nothing?** That is a stall on a lock.

### Before anyone resets

1. **Every finalizer operator publishes its votes at the stalled height**: for each round, what
   the key prevoted and precommitted, signed by the finalizer key. Count a finalizer that
   publishes nothing as having precommitted the stuck proposal in every round.
2. **Add up, round by round, the stake that precommitted the stuck proposal.**
   - **At most 1/3 of the stake in every round:** dropping the lock is safe as long as
     dishonest finalizers hold under 1/3 of the stake. All of them together with the honest
     precommits cannot reach the 2/3 a TFC needs.
   - **More than 1/3 in some round:** dishonest finalizers holding under 1/3 could add their
     own precommits and finish a TFC for the stuck proposal at any time, even years later.
     Dropping the lock is then a risk the operators choose to take, and the next step is what
     protects the honest ones.
3. **Each operator who will drop its lock says so, signed, before doing it**: the height, the
   proposal it was locked on, and that it is resetting. Nobody can prove a signature was never
   made. If a TFC for the stuck proposal appears later, these statements separate the operators
   who declared what they did from the ones who denied having precommitted, and only the second
   group has lied.
4. **Tell users** that the height stalled, which finalizers are resetting, and what is being
   decided in its place.

### Resetting

Enough locked finalizers have to reset that the stake free to vote for a new proposal reaches
2/3. No tool drops a lock at one height. Deleting `tenderlink.wal` is the wrong tool: it drops
the record of every height the key signed, not only this one.

### Case study: a stall on a short side chain

1. A partition splits the network. Finalizers holding 40% of the stake precommit a proposal V
   whose snapshot is on the shorter proof-of-work chain. V does not reach 2/3 precommits, so no
   TFC exists.
2. The partition heals and every node moves to the heavier chain.
3. The 40% are locked on V. The other 60% vote only for a snapshot on their own best chain, and
   V's is not on it. Nothing reaches 2/3.

Finalizers do not hold back that vote today: they vote for any valid proposal, so V is decided
off the best chain, and no later proposal is valid until proof of work returns to V's branch
(issue #315). Voting only for a snapshot on your own best chain is the rule proposed there.

Waiting does not end this stall. The height moves again only if proof of work returns to V's
branch, and miners have no reason to mine there.

Stalling is still the better of the two outcomes, because nothing was published. No miner cited
a TFC for V, and no wallet or light client was told V is final. Here 40% precommitted V in one
round, so the reset is the risky kind: dishonest finalizers holding 27% could finish the TFC.
If the operators reset, finality carries on along the heavier chain. If a TFC for V is revealed
later, it is the late one, it is for the short side chain, and the signed statements show who
acted openly. Had V been decided first, the TFC that every node holds would be the one to
abandon.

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
