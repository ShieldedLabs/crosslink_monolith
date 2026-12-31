# Dilated regtest

A two-node Crosslink regtest run under 90x time dilation, as a system test of a build: it
funds a wallet, bonds stake to both finalizers, bootstraps BFT from the chain and checks that
BFT keeps deciding while PoW runs. It exercises the node, the in-node wallet, the light-wallet
server, tenderlink and the finality rules together, which no unit test does. Its node templates
pin a short 150-block staking period and an activation height of 150, with the first roster at 450 and BFT starting at 1451, rather than using the
real-network seven-day calendar, and disable the shipped slashfork schedule so the system test
remains practical.

    zebra-crosslink/dilated_regtest/run.sh [TARGET]

Runs from Git Bash on Windows or a Linux shell; needs `curl`, `jq` and a `zebrad` built
with `phuild.bat zebra-crosslink Release Win64 -p zebrad`. Everything it writes goes to
`zebra-crosslink/dilated_regtest/out/` (ignored by git): the rendered node configs, both
state directories and both nodes' logs, with the pre-restart logs kept beside them as
`node<n>.log.1`. Exit status 0 is a pass. A run that has not finished after three minutes of wall
clock stops its nodes and fails.

## What it does

1. Renders `node0.toml.in` and `node1.toml.in` with the repository path and the launch time
   as `start_unix_time`, so apparent time starts at the real launch and runs 90x faster. Node 0
   starts with the internal miner on, node 1 with it off.
2. Waits for node 0's wallet to finish its first sync pass, mines to the activation height (150)
   with the regtest `generate` RPC (coinbase to the wallet's miner account; a coinbase output can
   be spent after 100 blocks) and moves 0.5 ZEC to the user account through
   `requestfaucetdonation`.
3. Bonds 0.1 ZEC to each node's finalizer address through `wallet_staking_action`, taking the
   addresses from each node's own `finalizer address:` startup line, and mines each
   transaction in. The bonds go in on the second staking day, which starts at height 300;
   the first starts at 150, while the wallet is being funded. Staking actions are illegal outside
   a staking day. Both bonds must be in the chain before the roster height (450),
   because BFT height 1's roster is the set of stakes at that height and an empty roster means
   BFT never starts.
4. Mines through `generate` until node 0's tip reaches the restart height, halfway between the
   height where BFT starts and `TARGET`: in batches of up to 100 blocks below that height,
   and above it four blocks at a time, each four waiting for BFT's next decision. BFT decides
   about once in 2.4 seconds of real time however fast blocks arrive, so blocks mined faster
   leave finality behind. It prints a sample of both nodes every 24 blocks.
5. Kills both nodes, moves their logs aside and starts them again against the same state
   directories, then mines on to `TARGET` (default 1501). The kill is hard, so each node comes
   back at its committed height rather than its old tip and re-mines the difference.
6. Checks both nodes and prints `PASS` or every failed check.

## What it checks

- Both nodes reach `TARGET` and agree on the tip within two blocks.
- Node 0 logged the bootstrap at the height where BFT starts (1451) and neither node reported an
  empty roster.
- No panic, and no `ERROR` line.
  every BFT block it builds.
- At least one BFT decision per four PoW blocks after activation, on both nodes.
- The final height is within 66 blocks of the tip on both nodes.
- Both nodes resumed BFT from their database after the restart, at no lower a height than they
  had decided before it, and neither re-ran the bootstrap. The resumed height may be one short
  of the decisions counted in the pre-restart log: a decision advances `bft_final_snapshot`
  before its row is written, so a kill in between loses that row and the height is decided
  again.
- Both nodes decided further BFT blocks after the restart.
- No `pos.chain` file exists anywhere under the output directory.

## Timing

The dilation applies to the consensus clock and the miner's pacing, all through
`zebra_debug_time::real_duration`. Tenderlink's request and round timers, transport and the wallet's
proving time run on real time. In a debug build `generate` takes about three seconds per block, so a
run to 1451 takes over an hour. Node 0's internal miner mines alongside it, at about three
blocks a second.

Mining must not pause once stake is placed. While the tip sits within σ of the last final
height every proposal is empty, both nodes prevote nil and each round's timeouts grow with the
round number, so a pause of three minutes has cost seven minutes of BFT recovery.

## Known noise

- `****** WALLET TREE ROOT MISMATCH at H` from node 0's wallet: the wallet's orchard tree
  disagrees with the tree state the light-wallet server reports, while the node itself accepts
  every transaction the wallet builds from that tree. The reported tree state is what is
  stale.
- `chain updates have stalled` from the sync progress task while the wallet is being funded.

## Towards a post-commit system test

- A mining toggle RPC (setting `wallet::GUI_ENABLE_MINE`) lets the run use the internal miner
  once stake is placed, cutting the time to BFT's start; a release build cuts the
  wallet's proving time further. The target is a full run in about two minutes.
- A `generate` that returns as soon as the block is submitted, rather than after the template
  round trip, would give the same speedup without a new RPC.
- The run is a step of every change under the rules in `CRATE_REMOVAL.md`, after the node tests pass
  and before its commit is pushed. Wired to a post-commit hook or a self-hosted runner it
  becomes the system test for every commit on `dev`.

## The four-node acceptance network

`zebrad` starts tenderlink when BFT activates. All finalizers in a test network must run the same
build.

The harness below funds and bonds through a headless `crosslink-wallet` (with `--faucet`) linked
to node 0 over STP, which serves the `wallet_*` and `requestfaucetdonation` JSON-RPCs.

Build and run the real four-node acceptance network from the repository root:

```sh
cargo build --manifest-path zebra-crosslink/Cargo.toml --locked -p zebrad --bin zebrad --profile release-iter
cargo build --manifest-path crosslink-wallet/Cargo.toml --release --bin crosslink-wallet
python3 zebra-crosslink/dilated_regtest/bft_network.py selftest
python3 zebra-crosslink/dilated_regtest/bft_network.py run \
  --binary "$PWD/zebra-crosslink/target/release-iter/zebrad" \
  --wallet "$PWD/crosslink-wallet/target/release/crosslink-wallet" \
  --crash-restart
# A separate fresh network also exercises late admission and a withholding/offline finalizer:
python3 zebra-crosslink/dilated_regtest/bft_network.py run \
  --binary "$PWD/zebra-crosslink/target/release-iter/zebrad" \
  --wallet "$PWD/crosslink-wallet/target/release/crosslink-wallet" \
  --late-finalizer --offline-finalizer --crash-restart
```

The Python 3.11+ harness requires Linux `unshare` and `ip`, and refuses to fall back from a
fresh rootless network namespace to the host network. It creates a new private output directory,
prints its path, and preserves configs, boot logs, certificates, PoW-prefix checks and results.
`--out` can name a **new** directory. It starts only local owned children, funds and bonds four
finalizers, and checks post-restart progress.
`restart-signer.json` proves a survivor received a new certificate signed by the restarted member;
`accepted-carrier.json` records an actual common PoW header carrying a retained post-restart BFT
decision in the header's fat pointer. These are a shared BFT checkpoint and evidence of
resumed signing, not an exhaustive BFT-prefix comparison or an independent power-loss proof.
The default deadline is one hour. Use the optimized build above for production-sized timing
checks: unoptimized full-image validation and signing can exceed the protocol's service budgets.

For a remotely deployed testnet, use the existing node configuration, initial-peer discovery,
wallet/staking and bootstrap procedures with fresh chain state and fresh identities. The harness's
predictable identities and short calendar are local test fixtures, **not deployment keys**.

Tenderlink keeps one atomic signing image per key in `tenderlink.img`, beside the seed, so deleting
the state keeps it. The image is `4096 + 3*Bmax + 556*Nmax` bytes
after a 48-byte header naming the key and the image size, so deployment limits cannot silently
change on reopen. A mutation writes the changed regions to `tenderlink.journal`, syncs it,
then writes them in place; a crash leaves the old image or the new one. Every acknowledged
mutation is synced before output. A storage failure stops signing.
Tenderlink's workspace, evidence ownership and queued host requests have explicit bounds; STP has
separate message/reassembly/inbox/outbox bounds. These are not a whole-node RSS bound or a bound
on the chain database.
