# Migrating Crosslink tooling from `main` to `dev`

### STP 12: pqIK3 addresses

Crosslink node, wallet, and visualizer STP endpoints now use pqIK3. Every STP address and
wallet control key from `main` is dead: copy new ones from the new programs. Editing the
selector (`-fCmrBqp`) of an old address does not convert it, and a node refuses to start with
one in `state.network_initial_peers`.

A release build has its network's seed nodes built in, so leave `state.network_initial_peers`
out. A featurenet build made before those nodes' addresses are in
`zebra-crosslink/zebrad/src/config.rs` has none: list them yourself.

- **What this is:** a list of everything that tooling and nodes built against branch `main` have to change to work with branch `dev`, which is to be deployed onto `main` as a featurenet. It is written for operators and for a coding agent that has a checkout of this repository. Unless a line says otherwise, heights, names and peers are those of a featurenet build, which has the `// @Featurenet` lines of the source active. See [Which network a build joins](#which-network-a-build-joins).
- **Commit range:** Old = release `v23`, commit `d3e79b7d4d928c375806709bd244418472e72637`. Below, `main` means that release. New = the commit of `dev` that holds this file, which is built on Zebra 8.0.1 and librustzcash 0.32.0.
- **Check any claim yourself:** `git show v23:<path>` prints the old file, `git show HEAD:<path>` the new one with `dev` checked out, and `git diff v23 HEAD -- <path>` the change.

Conventions:

- Every path is relative to the repository root. A path marked "(main)" exists only in the old commit.
- `‖` means "followed by": the byte strings are concatenated with no separator.
- LE = little-endian. "Byte-reversed hex" = the bytes are reversed, then written as hex, as Zcash shows block hashes and transaction IDs.
- PoW = the proof-of-work chain. BFT = the finality protocol that finalizers vote in.
- Trailing Finality Certificate (TFC) = one block of the BFT chain. It finalizes a PoW block.
- Finalizer = a node that votes on TFCs. Roster = the finalizers that hold stake, largest first.
- Bond = an amount of cTAZ locked by a staking action and delegated to a finalizer.
- Fat pointer = the 60 bytes in a PoW block that name a TFC and its signers. The signers' signatures travel beside the block.
- 1 cTAZ (the test coin) = 100,000,000 zats.

## Contents

1. [Do this first](#do-this-first)
2. [Networks, chain identity and activation heights](#networks-chain-identity-and-activation-heights)
3. [Node configuration](#node-configuration)
4. [Commands, files on disk and logs](#commands-files-on-disk-and-logs)
5. [JSON-RPC](#json-rpc)
6. [gRPC (light wallet server)](#grpc-light-wallet-server)
7. [Wallet app and visualizer feed](#wallet-app-and-visualizer-feed)
8. [Peer network and transport](#peer-network-and-transport)
9. [Block format](#block-format)
10. [Fat pointer and TFC formats](#fat-pointer-and-tfc-formats)
11. [Finalizer identity, address and keys](#finalizer-identity-address-and-keys)
12. [Staking actions and transactions](#staking-actions-and-transactions)
13. [Renamed names](#renamed-names)
14. [How to verify](#how-to-verify)
15. [Where the ZIP drafts and the code disagree](#where-the-zip-drafts-and-the-code-disagree)
16. [Zebra 8.0.1: money and consensus](#zebra-801-money-and-consensus)
17. [Unknown or unverified](#unknown-or-unverified)

## Do this first

Find the kind of tooling you maintain and do its list in order. Most tooling matches more than one list.

### Node operator

1. Build `zebrad` from `dev`. On x86-64 it needs a CPU with AVX2, BMI2, FMA, AES and PCLMULQDQ, and names what is missing when it starts. Keep `RUSTFLAGS` unset, or the certificate prover is built many times slower. Decide which network you build for: see [Which network a build joins](#which-network-a-build-joins).
2. Stop the old node. Copy its `secret.seed` and the `tenderlink` files beside it somewhere safe: they hold your keys on the old chain. Its chain database cannot be reused; the new node starts an empty one and syncs from genesis.
3. Find the config file. `zebrad -c <file>` reads the file you name. Without `-c`, `zebrad` reads `crosslink_s1_v2_zebrad.toml` in `~/.config` on Linux, `~/Library/Preferences` on macOS or `%LOCALAPPDATA%` on Windows, and runs on defaults when that file is missing. It does not look at a file of another name there, such as `zebrad.toml`. This guide says `zebrad.toml` for whichever file you use. Delete the whole `[crosslink]` table from it. Move its keys using the table in [Node configuration](#node-configuration), except `[[crosslink.slashforks]]`: delete that one. Its rule is for the old chain, and the node refuses to start with it. A leftover `[crosslink]` table stops the node from starting.
4. In `zebrad.toml`, delete the line `network = "Testnet"` from `[network]`. Delete the whole `[network.testnet_parameters]` table, with every table whose name starts with `network.testnet_parameters`. Keep the other keys of `[network]`, such as `listen_addr`. Unset the environment variable `ZEBRA_NETWORK__NETWORK`. The node then uses the network built into the program. A node also starts with an old line and table left in: when the table's `network_magic` is one of Crosslink's (`CNi` or `ClT` and any last byte), it ignores both, uses the built-in network, and prints a warning that begins `ignored these config keys`. Delete them anyway. A table with any other magic is used as written. The line without a table stops the node from starting.
5. Delete the keys `initial_testnet_peers` from `[network]` and `network_initial_peers` from `[state]`. The node then uses the peers built into the program. A list that is left in replaces the built-in one. With a `state.network_initial_peers` list from `main`, the node refuses to start: `invalid configured seed: requires a pqIK3 address with a 32-byte identity`.
6. If `state.cache_dir` is set, point it at a new, empty directory, and set `state.seed_file` to an absolute path outside it where no file exists yet. The node makes a new seed there at its first start. With the old directory it refuses: `seed ... is missing but state directory ... is not empty`. With neither key set, the node makes a new seed in the new chain's own directory.
7. If you mine, give `mining.miner_address` a transparent address or a unified address with an Orchard receiver. The node refuses to start with an address that has a Sapling receiver alone. Take the address from the new wallet app: the same seed gives other addresses than before, and the new wallet does not show coins paid to an old one. See [Wallet addresses](#wallet-addresses).
8. Remove `--headless` and `--fixup-db-stake` from every command line. Both are unknown arguments.
9. Set `state.network_local_port` to a UDP port of your choice and open it in the firewall, so that other nodes can connect to yours. Left out, the port changes at every start. To serve wallets on other machines, open two more ports. See [Ports](#ports).
10. Decide whether the node proves certificates. It does unless told otherwise. With 100 finalizers, proving wants 4 or more cores and 8 GB of memory. On a smaller machine set `state.prove_certificates = false`: the node still follows the chain, mines and votes. See [Certificate proofs](#certificate-proofs). Leave `state.keep_all_signatures` off unless you run a seed node.
11. Start the node and check its network. Call `getblocksubsidy` with the height 1: `fundingstreams` must hold two entries, one of 12% and one of 8% of the block subsidy. Anything else means the config describes another network: go back to step 4. The JSON-RPC server listens on `127.0.0.1:8232` unless `rpc.listen_addr` says otherwise. It asks for the header `content-type: application/json` and for the name and password in the file `.cookie` in `rpc.cookie_dir`. That directory is `~/.cache/zebra` on Linux, `~/Library/Caches/zebra` on macOS and `%LOCALAPPDATA%\zebra` on Windows, unless you set it:

    ```sh
    curl -u "$(cat /path/to/.cookie)" -H 'content-type: application/json' http://127.0.0.1:8232 -d '{"id":1,"method":"getblocksubsidy","params":[1]}'
    ```

    The node calls its network `UnknownTestnet` in its first line, its logs and its database path. That is the built-in network's name, and it is the same for Nightly and the featurenet.
12. Wait for peers. The RPC `getpeerinfo` lists them. The node dials its seed nodes at once, gives a dial up to 30 seconds, and tries again, so an empty list in the first minutes is no fault. If it stays empty, check that outgoing UDP is allowed and that no old peer list is left in the config. Until the node has had a peer and has caught up, `getblocktemplate` answers `Zebra has not synced to the chain tip` and the node mines nothing.
13. Plan updates: a build stops itself 14 days of blocks after its release height. See [End of support](#end-of-support).

### Finalizer operator

1. Do the node operator list.
2. Make a new seed, as step 6 of that list does. Never point `state.seed_file` at the seed of a finalizer on `main`. Your identity, address and signing keys are all new, and no stake carries over. Publish the new `zfintest1…` address to your delegators.
3. Set the same `state.bft_payload_mode` as every other finalizer of the network. The default is `"inline"`.
4. Connect a wallet app that is allowed to control the node. Put the address that the node logs as `Crosslink STP address` in the wallet's `[server] stp`, and `listen = "127.0.0.1:18237"` under `[rpc]`. Start the wallet, with `--headless` on a server. It prints its `STP client key`. Put that key in the node's `[stp] control_keys` and restart the node; the wallet connects again by itself.
5. Get an active bond delegated to your address. It must land in a staking day (see [Activation heights and staking calendar](#activation-heights-and-staking-calendar)). The amount of a new bond is a power of ten in zats: 10,000,000 zats is 0.1 cTAZ. To make one from your own wallet without its window:

    ```sh
    curl http://127.0.0.1:18237 -d '{"id":1,"method":"wallet_staking_action","params":[{"Create":{"amount_zats":10000000,"target_finalizer":"zfintest1..."}}]}'
    ```

6. Once the bond is mined, publish a hot key, at any height. A finalizer with no published hot key is left off the voting roster, whatever its stake. The wallet has no button for it:

    ```sh
    curl http://127.0.0.1:18237 -d '{"id":1,"method":"wallet_staking_action","params":[{"PublishHotKey":{"key_version":1}}]}'
    ```

    A reply with a `txid` means that it was sent. `Insufficient funds` right after making the bond means that the wallet's change is not spendable yet: send it again when the bond has three confirmations. In the Windows command prompt, put the body in double quotes and write each quote inside it as `\"`.
7. To be on the roster of BFT height 1, have both the bond and the hot key on chain at or below height `h1`, which is 38,016. Later, a finalizer votes from the first BFT height whose roster snapshot has both, usually minutes after the hot key is mined.
8. Check that your votes count. The node logs `bft.pq_stats` when it completes a certificate: `signed_as_version` is the hot key version you published, and your `identity` appears in `signer_ids`. A certificate needs only a quorum, so some leave you out.
9. Back up `secret.seed`, `tenderlink.img` and `tenderlink.journal` together. Never run one seed on two machines. Read `FINALIZER_RECOVERY.md`.
10. Expect every start to take a few seconds more than on `main`: the node makes its signing keys again from the seed, on every core. See [Keys that a node derives from `secret.seed`](#keys-that-a-node-derives-from-secretseed).
11. To stop being a finalizer, take all stake off your address. Unconverted rewards count as stake, so a finalizer whose bonds are all unbonded keeps a small seat.
    1. Turn the rewards into a bond, on any day. `getfinalizerrewardbalance` on the node gives the amount as `balance`. Do it at least `STAKING_ACTION_DELAY` blocks before the staking day you leave on, so that this bond can be unbonded on the same day as the others:

        ```sh
        curl http://127.0.0.1:18237 -d '{"id":1,"method":"wallet_staking_action","params":[{"ConvertFinalizerReward":{"amount_zats":167345}}]}'
        ```

    2. On the staking day, unbond each of your bonds. `wallet_staking_positions` lists them under `active`, with the bond key as `pk`. People who delegated to you unbond or redelegate their own bonds.

        ```sh
        curl http://127.0.0.1:18237 -d '{"id":1,"method":"wallet_staking_action","params":[{"Unbond":{"bond_key":"..."}}]}'
        ```

    3. Keep the node running until `get_tfl_roster_zats` shows almost no `voting_power` for your identity. Until then the quorum counts on your vote. The rewards earned since step 1 stay as a very small stake.
    4. On a later staking day, send `{"Withdraw":{"bond_key":"..."}}` for each bond. It needs `STAKING_ACTION_DELAY` blocks after the unbond, and the unbond must be final. `wallet_staking_positions` lists a bond that still has to wait for its staking day under `unbonding`, with the first block it can be withdrawn in as `withdrawable_from`, and one that can go into the next block under `withdrawable`. The wallet does not see finality: the node refuses a withdrawal while the unbond is not final, so send it again later.

### Block explorer or indexer

1. Replace the block parser: the fat pointer sits outside the header, and the block hash covers the Zcash header alone. See [Block format](#block-format).
2. Replace the fat pointer parser. See [Fat pointer](#fat-pointer).
3. Replace the transaction parser for version 7, and the staking action parser with it: an action is a bundle of the ZIP 248 format. See [Action bodies](#action-bodies).
4. Show every action kind: Create, Redelegate, Unbond, Withdraw, ConvertFinalizerReward and PublishHotKey.
5. Remove any limit of 12 finalizers. The voting roster holds up to 100. Draw all of them, and design tables, charts and signer lists for 100 rows. The roster RPCs return every finalizer with stake, past 100 as well.
6. Read `finalizer_address` as an optional `zfin…` string. Key your finalizer table by identity (`pub_key`).
7. Use consensus branch ID `0xc9c6a952` for a transaction in a block from the Crosslink activation height (17,280), and `0x42e13092` below it.
8. Raise your block size limit from 100,000 to 2,000,000 bytes.
9. Reset the index. Every height, hash, bond, finalizer and address belongs to a new chain.
10. Index every PublishHotKey action if you verify signatures. No RPC returns a finalizer's hot key.
11. Read a bond's value from `getbondinfo`. Remove code that splits each block's reward among the bonds. See [Rewards and bond values](#rewards-and-bond-values).

### Wallet or exchange integration

1. Send all `wallet_*` calls and `requestfaucetdonation` to the wallet app. `zebrad` answers them with "method not found". See [Methods moved to the wallet app](#methods-moved-to-the-wallet-app).
2. Rename the staking request variants and the reply's `kind` values. See [Staking requests](#staking-requests).
3. Accept `zfin1…`, `zfintest1…` and `zfinregtest1…` finalizer addresses. Refuse `zfinv1…`.
4. Connect to the light wallet server over TLS, with the node's self-signed certificate trusted or pinned, or put the server in `plaintext` mode on loopback.
5. Sign with the consensus branch ID of the next block: `0xc9c6a952` from the Crosslink activation height (17,280), `0x42e13092` below it. Transaction version 7 stays, with version group `0x8787A320` and the ZIP 248 format.
6. If you derive bond keys yourself, make BLINCS keys from the new derivation strings, and put the detection tag in each Create and ConvertFinalizerReward. See [Bond keys](#bond-keys).
7. Treat every balance, address history and transaction ID from the old chain as gone.
8. Replace every stored address of a Crosslink wallet. The same seed or phrase gives new ones. See [Wallet addresses](#wallet-addresses).

### Deploy scripts, monitoring and faucet

1. Write `state.seed_file`. Stop writing `[crosslink]`.
2. Replace the magic, the chain directory name and any hard-coded data path.
3. Replace log matches on `bft.*` event names. See [Log events](#log-events).
4. Every Prometheus metric name of `main` exists on `dev`, by a text search of both, so dashboards built on them need no change. `dev` has more, such as `rpc.submitblock.outcomes.total`, `sync.restart.count` and `state.finalized.value_pool.fdldf`.
5. Drop calls to `zebrad migrate-seed` and `zebrad fixup-db-stake`.
6. For a faucet, run the wallet app with `[rpc] faucet = true` and send `requestfaucetdonation` to it.
7. If you use Deploylink (`https://github.com/ShieldedLabs/deploylink`), update to its commit `Config: Read each node's peer address from its log and join the peers after the first start` or later. An earlier one writes peer addresses of `main`'s form, with which a node from `dev` refuses to start. The config it writes names no network, so a node joins the one its build was made for, and it gives each node its own `seed_file`. It writes the config when it creates a node. The config of a node that an older Deploylink created keeps `network = "Testnet"`, a `[network.testnet_parameters]` table and peer lists: delete them all as in steps 4 and 5 of [Node operator](#node-operator), or the node refuses to start. A config that sets `explicit_bft_key_seed` is left as it is by its `vps-file-templates/init.sh`; move that one by hand.

## Networks, chain identity and activation heights

### Which network a build joins

The source holds two sets of constants on adjacent lines marked `// @Nightly` and `// @Featurenet`. A build uses one whole set, and the other is commented out. The featurenet is the public network. Nightly is Shielded Labs' own network for testing `dev`, and it restarts often. Find the lines with `git grep -n -E '@(Nightly|Featurenet)'` and see which set is active before you build. To build for the other network, switch every pair.

| Item | Old featurenet (`main`) | New featurenet | Nightly | Where in the repo |
|---|---|---|---|---|
| Network magic | `ClT1` | `ClT2` | `CNiD` (`CNi1` on `main`) | `CROSSLINK_FEATURENET` and `CROSSLINK_NIGHTLYNET` in `zebra-crosslink/zebra-chain/src/parameters/constants.rs` |
| Chain directory name | `crosslink_featurenet_20261001` | `crosslink_featurenet_<launch date>`. The launch date is not decided yet. It will be written as eight digits: year, month, day. | `crosslink_nightly_20270107` | `CHAIN_DIRECTORY` in `zebra-crosslink/zebrad/src/config.rs` |
| Chain directory name in the wallet app | | the same as the node's | the same as the node's | `NODE_CHAIN_DIRECTORY` in `crosslink-wallet/src/wallet/config.rs` |
| Old chain directory that the node imports from | `crosslink_featurenet_20260929_staking3d` | none (`OLD_CHAIN_DIRECTORY` deleted) | none | `zebra-crosslink/zebrad/src/config.rs` |

What to do: replace the magic and the directory name wherever your tooling writes or parses them. The chain directory is appended to the state cache directory.

Finalizers' hot keys on this network are BLINCS, so `cargo build -p zebrad --release` needs no feature arguments. The feature `expensive-signatures` of `zebrad`, `crosslink-wallet` and `crosslink-cold-signer` makes them Ed25519 with ML-DSA-44; a build with it is called a hybrid build here. A hybrid build and a default build refuse each other's blocks, so the magics built into a hybrid build have the top bit of the last byte set (for `ClT2`, 50 becomes 178). Leave the network out of a hybrid network's configs too: each build uses its own magic. Build every program of one network the same way. The chain directory has the same name in both, so give each its own `state.cache_dir` on one machine.

The wallet app and `crosslink-cold-signer` have no magic. The wallet reaches the network through the node or light wallet server in its config, and the cold signer works offline.

What the config's `[network]` table does to the network the node joins (`load_with_env` in `zebra-crosslink/zebrad/src/config.rs`):

| In the config | Network the node uses |
|---|---|
| No `network` key in `[network]` | The one built into the program. A `[network.testnet_parameters]` table is not used, but a key in it that `dev` does not know still stops the node. This is the right config for almost every node. |
| `network = "Testnet"` and a `[network.testnet_parameters]` table whose `network_magic` is `CNi` or `ClT` and any last byte | The one built into the program. The line and the whole table are ignored, with the warning `ignored these config keys`. The same holds for a `[network.network]` table, which is how `zebrad generate` writes them. |
| `network = "Testnet"` and a `[network.testnet_parameters]` table with another magic | The one the table describes. Every key the table leaves out takes a default that can differ from the built-in network's. |
| `network = "Testnet"` alone, or `ZEBRA_NETWORK__NETWORK=Testnet` with no table | None: the node refuses to start, and the error names the line to delete and the network the program was built for. |
| `network = "Regtest"`, with or without a table | Regtest, with the table's parameters. With no upgrade heights in the config, every upgrade through Canopy activates at block 1 and no later one does, Crosslink included, and the node gives no error. For a Crosslink Regtest put `NU8 = 1` and `Crosslink = 17280` under `[network.testnet_parameters.activation_heights]`. That height is the built-in one, and without a `[network.testnet_parameters.crosslink]` table the node accepts no other. For a shorter calendar, copy that table from `zebra-crosslink/dilated_regtest/node0.toml.in`. If the config sets `bootstrap_activation_height` under `[network.testnet_parameters.crosslink]`, leave the `Crosslink` line out: it takes that height. |

Write the table only for a private network of your own. It has to state all of the following to have the same rules as the built-in network. Replace `network_magic` with four numbers of your own that do not begin with 67, 78, 105 or 67, 108, 84, and list your network's nodes in `state.network_initial_peers`.

```toml
[network]
network = "Testnet"
initial_testnet_peers = []

[network.testnet_parameters]
network_magic = [77, 121, 78, 49]
slow_start_interval = 0

[[network.testnet_parameters.funding_streams]]

[network.testnet_parameters.funding_streams.height_range]
start = 1
end = 99999999

[[network.testnet_parameters.funding_streams.recipients]]
receiver = "ECC"
numerator = 12
addresses = ["tmNGjc7LeMadZawmuUJhCPfWb3k19EvpMBy"]

[[network.testnet_parameters.funding_streams.recipients]]
receiver = "MajorGrants"
numerator = 8
addresses = ["tmB55gaBchs8a1EgEz65Gw333KLp9reCDCq"]
```

| Left out of the table's config | Result |
|---|---|
| `slow_start_interval = 0` | The node refuses to start: `InvalidSubsidySchedule`, whose message begins `scheduled issuance through the maximum supported height` |
| `funding_streams` | The public testnet's streams, so a different chain |
| `network_magic` | The node refuses to start: `incompatible testnet parameters require network_magic distinct from public Testnet` |
| `initial_testnet_peers` in `[network]` | The node refuses to start: `cannot use default initial peers with incompatible testnet` |

The built-in peers are in `crosslink_default` in the same file: `state.network_initial_peers` for the STP network and `network.initial_testnet_peers`. In a featurenet build they are the featurenet's nodes. A node with neither key in its config needs no peer list.

### Values that stay the same

| Item | Value on both branches | Where in the repo |
|---|---|---|
| Genesis block hash | `05a60a92d99d85997cce3b87616c089f6124d7342af37106edc76126334a2c38` | `zebra-crosslink/zebra-chain/src/parameters/network/testnet.rs` |
| Transaction version for staking | 7 (the version group and the format differ, see [Action bodies](#action-bodies)) | `V7_TX_VERSION` |
| `FINALITY_LIVENESS_ALLOWANCE` | 3 | `librustzcash/zcash_primitives/src/bft.rs` |

The old and new chains share a genesis hash. Tell them apart by the network magic, or by the hash of a later block. Never use the genesis hash for that.

### Network upgrades and branch IDs

| Item | Old | New | What to do |
|---|---|---|---|
| Upgrades on the test chain | Nu6_3 from height 1, then `FeaturenetUpgrade1` at 55,296, `FeaturenetUpgrade2` at 165,000, `FeaturenetUpgrade3` at 189,000, `FeaturenetUpgrade4` at 213,000, `FeaturenetUpgrade5` unscheduled | Genesis at 0, every upgrade through Nu8 at 1, `Crosslink` at 17,280 | Replace every height test for the five upgrades with one for `Crosslink`. Every Crosslink rule holds from its height, and below it the rules are Zcash's. |
| Consensus branch IDs | `0x46545531`, `0x46545532`, `0x464e5533`, `0x464e5534`, `0x464e5535` for the five upgrades | `0x42e13092` (Nu8) from 1, `0xc9c6a952` (Crosslink) from 17,280 | Delete the five IDs. Pick the ID by block height. |

Where: `librustzcash/components/zcash_protocol/src/consensus.rs`, `zebra-crosslink/zebra-chain/src/parameters/network_upgrade.rs`.

### Activation heights and staking calendar

| Constant | Meaning | Old featurenet | New featurenet | Nightly |
|---|---|---|---|---|
| `activation_height` (h0) | The `Crosslink` upgrade activates: the first block under Crosslink's rules, and the first that may carry a staking action | 20,736 | 17,280, which is one period | 150 |
| `roster_offset` (h1 − h0) | The stake at h1 picks the first voting roster | 13,824 | 20,736, which is period + window, so h1 is 38,016 | 150, so h1 is 300 |
| `finality_offset` (h2 − h0) | The BFT chain and the staking subsidy start at h2. Blocks at or below it carry a null fat pointer. | 15,552 | 25,920, which is 3 × period / 2, so h2 is 43,200 | 251, so h2 is 401 |
| `finality_wait` | h2 − h1 must be more than this many blocks | the reorganization limit | 1,000, the reorganization limit | 100 |
| `STAKING_PERIOD` | Blocks from the start of one staking day to the next | 10,368 | 17,280, five days at 25 seconds a block | 150 |
| `STAKING_DAY_WINDOW` | Blocks in a staking day | 3,456 | 3,456, one day | 70 |
| `STAKING_ACTION_DELAY` | Least number of blocks from create to unbond, and from unbond to withdraw | 3,457 | 3,457 | 71 |
| `SLASH_ANALYSIS_WINDOW` | 2 × period − window | 17,280 | 31,104 | 230 |
| `active_roster_max_n` | Most finalizers that vote at a height | 12 | 100 | 100 |

Where: `CROSSLINK_ACTIVATION_HEIGHT` in `librustzcash/components/zcash_protocol/src/consensus.rs`; `PROTOTYPE_PARAMETERS` in `librustzcash/zcash_primitives/src/bft.rs`; the staking constants in `librustzcash/zcash_primitives/src/transaction/staking.rs`.

What to do: read these from the file for the build you run. Do not hard-code one set for both networks. A block is in a staking day when `height % STAKING_PERIOD < STAKING_DAY_WINDOW`. Staking opens at h0, so the staking day that the calendar gives at height 0 takes no staking actions. The first two that do are heights 17,280 to 20,735 and 34,560 to 38,015. Both come before h1.

### Other consensus limits

| Item | Old | New | Where in the repo | What to do |
|---|---|---|---|---|
| Confirmation depth σ (PoW headers a TFC carries) | 4 | 30 | `bc_confirmation_depth_sigma` in `librustzcash/zcash_primitives/src/bft.rs` | Expect the final height to trail the tip by 31 blocks or more, about 13 minutes at 25 s a block. Raise any alert on that distance, and any time a wallet, exchange or explorer allows for a payment to become final. A TFC takes about 45 KB. 30 is the test networks' setting for now and may change before the release; Mainnet's σ is set through the ZIP process. Read σ from the code of the release. |
| Proposer of a BFT round | drawn by stake afresh for each round | one order of the whole roster per height, drawn by stake and repeated | `Config::proposer` in `tenderlink/src/engine.rs` | Do not predict the proposer from the height and round alone. |
| Deepest reorganization a node follows (`MAX_BLOCK_REORG_HEIGHT`) | 99 blocks | 1,000 blocks | `librustzcash/components/zcash_protocol/src/consensus.rs` | Be able to undo 1,000 blocks. |
| Largest block (`MAX_BLOCK_BYTES`) | 100,000 bytes | 2,000,000 bytes | `zebra-crosslink/zebra-chain/src/block/serialize.rs` | Raise buffers, body limits and database columns. |
| Largest transaction the mempool takes (`MAX_STANDARD_TX_SIZE`) | no limit below the block's | 320,000 bytes | `zebra-crosslink/zebra-consensus/src/transaction/check.rs` | Split a larger transaction. A block may still hold one. |
| Largest transaction message between peers (`MAX_TX_BYTES`) | equals `MAX_BLOCK_BYTES` | equals `MAX_BLOCK_BYTES` | `zebra-crosslink/zebra-state/src/new_network/tx_relay.rs` | Raise a custom peer's buffers. |
| Transaction message budget (`TX_MESSAGE_BUDGET`) | 1,048,576 bytes | `MAX_TX_BYTES + 3 + 4` | same file | Only a custom peer needs this. |
| Largest TFC proposal (`PROPOSAL_MAX_SIZE`) | 1,048,576 bytes | 1,048,576 bytes | `tenderlink/src/lib.rs` | Nothing. |
| Block time limit: at most 90 minutes past the median time of earlier blocks | from height 653,606 on every test network | from height 2 on configured test networks (Nightly and Featurenet); from 653,606 on the public testnet and Regtest | `is_max_block_time_enforced` in `zebra-crosslink/zebra-chain/src/parameters/network.rs` | A miner that sets block times itself must obey it. |
| Minimum-difficulty blocks | allowed from `minimum_difficulty_start_height` | none | `zebra-crosslink/zebra-chain/src/parameters/` | Delete special handling of minimum-difficulty blocks. |
| Blocks that the difficulty is averaged over | 17 | 102 at every height (`POST_NU7_POW_AVERAGING_WINDOW`). Blocks up to height 102 have the network's easiest difficulty. | `zebra-crosslink/zebra-chain/src/parameters/network_upgrade.rs` | Change any code that computes the next difficulty. |
| Quorum of a certificate | strict rule from `FeaturenetUpgrade2` | always `3 × signed stake > 2 × roster stake` | `zebra-crosslink/zebra-state/src/new_network/bft.rs` | Use the strict test at every height. |

If you start a chain of your own, someone has to stake before h1. Create a bond in a staking day at or after h0 and at or below h1 (heights 17,280 to 20,735 or 34,560 to 38,015), and have the finalizer's hot key on chain by h1. With no stake at h1 the BFT chain does not run, and the log says `has an empty roster`. From h2 on, the staking half of a block that has nobody to pay it to moves to the balance of removed funds. Where: `zebra-crosslink/zebra-state/src/service/non_finalized_state/chain.rs`.

### End of support

A node warns, then stops, when the chain passes a height computed from its release height. One day is counted as 3,456 blocks. The check is off on Regtest.

| Item | Old | New |
|---|---|---|
| `ESTIMATED_RELEASE_HEIGHT` | 292,450 | 0 |
| Days before it warns | 7 (`EOS_WARN_AFTER`) | 7 (`EOS_WARN_DAYS`) |
| Days before it stops (`EOS_PANIC_AFTER`) | 14 | 14 |
| First height at which it warns | above 316,642 | above 24,192 |
| First height at which it stops | above 340,834 | above 48,384 |

Where: `zebra-crosslink/zebrad/src/components/sync/end_of_support.rs`. What to do: alert on the log text `Your Zebra release is too old and it will stop running`. The stop message starts with `Zebra refuses to run`. The RPC `getdeprecationinfo` gives the height at which the node stops. A supervisor that restarts the node will loop until you install a newer release.

## Node configuration

`zebrad` refuses a config file that has a section or key it does not know. These sections exist on `dev`: `consensus`, `metrics`, `network`, `state`, `tracing`, `sync`, `mempool`, `notify`, `rpc`, `mining`, `health`, `zcashd_compat`, `lightwalletd`, `stp`, `debug_time_dilation`. Where: `zebra-crosslink/zebrad/src/config.rs`.

Environment variables use the form `ZEBRA_SECTION__KEY`, with two underscores. A variable whose name ends in `password`, `secret`, `token`, `cookie` or `private_key` is refused.

### Moved and deleted keys

Old definitions: `zebra-crosslink/zebra-crosslink/src/lib.rs` (main), module `config`. New definitions: `zebra-crosslink/zebra-state/src/config.rs` and `zebra-crosslink/zebrad/src/lightwalletd.rs`.

| Old key | New key | What to do |
|---|---|---|
| `[crosslink]` (whole table) | deleted | Delete the table header too. |
| `crosslink.public_address` | `state.bft_public_address` | Delete it. The new key has no effect: peers reach a finalizer on the node's own port. |
| `crosslink.seed_file` | `state.seed_file` | Write a new path, where no file exists yet. The node makes a new seed there: see step 6 of [Node operator](#node-operator). |
| `crosslink.explicit_bft_key_seed` | deleted | Put the node's 32-byte secret in the file that `state.seed_file` names. The finalizer identity differs from the old one in every case. |
| `crosslink.bft_peers` | deleted | Delete it. For a network of your own, list peers in `state.network_initial_peers`. |
| `crosslink.disable_the_headless_wallet` | deleted | Delete it. `zebrad` has no wallet. |
| `crosslink.public_lightwallet_server` | `lightwalletd.public` | Move the value. |
| `crosslink.lightwallet_server_listen_addr` | `lightwalletd.listen_addr` | Move the value. |
| `crosslink.lightwallet_server_ready_port` | `lightwalletd.ready_port` | Move the value. |
| `crosslink.slashforks`, alias `crosslink.hardforks` | `state.slashforks` | Delete every rule made for the old chain. The new chain starts with none. See [Slash fork entries](#slash-fork-entries). |
| `crosslink.disable_shipped_slashforks`, alias `crosslink.disable_shipped_hardforks` | `state.disable_shipped_slashforks` | Move the value. See [Slash fork entries](#slash-fork-entries). |
| `network.network = "Testnet"` | deleted, for the built-in network | Delete the line. It is ignored when an old table is beside it; alone it stops the node from starting. See [Which network a build joins](#which-network-a-build-joins). |
| `[network.testnet_parameters]` (whole table) | deleted, for the built-in network | Delete the table and its sub-tables. One with a Crosslink magic is ignored with a warning. The rows below that name it are for a network that needs the table. |
| `network.initial_testnet_peers`, `state.network_initial_peers` | same names, with built-in defaults | Delete both to use the built-in peers. A `state.network_initial_peers` entry from `main` stops the node from starting. |
| `state.elasticsearch_url`, `state.elasticsearch_username`, `state.elasticsearch_password` | deleted, with the `elasticsearch` cargo feature | Delete all three. |
| `network.testnet_parameters.activation_heights.FeaturenetUpgrade1` … `FeaturenetUpgrade5` | deleted | Delete all five. In a table that is not ignored, one of them stops the node from starting. |
| `network.testnet_parameters.minimum_difficulty_start_height` | deleted | Delete it. In a table that is not ignored, it stops the node from starting. |
| `network.testnet_parameters.crosslink.bootstrap_staking_height` | `bootstrap_activation_height` in the same table | Move the value. |
| `network.testnet_parameters.crosslink.bootstrap_roster_height` | `bootstrap_roster_offset` | Write the height less the activation height. |
| `network.testnet_parameters.crosslink.bootstrap_activation_height` | `bootstrap_finality_offset` | Write the height less the activation height. The old name is kept for the height staking opens at, so a value left in place is read as that. |
| `state.network_checkpoint`, default height 125,202 and hash `000055cc297557ecec82269320a987d4431a16e05e6f86878c9ef90028eda120` | default none, written as `height = 0`, `hash = ""` | Delete a copied old value. It names a block of the old chain. |

### New keys

| Key | Meaning | Default |
|---|---|---|
| `state.seed_file` | Absolute path of the node's 32-byte secret. Must be outside `state.cache_dir`. Required when `state.cache_dir` is set. | `<local data dir>/crosslink/<chain directory>/secret.seed` |
| `state.bft_public_address` | Accepted and not used: finality runs on the node's own port and key. Leave it unset. | none |
| `state.explicit_bft_intent_counter` | Counter that selects the finalizer address's intent secret | searched for by the node |
| `state.prove_certificates` | Make [certificate proofs](#certificate-proofs) on this node. Set `false` with fewer than 4 cores or less than 8 GB of memory. | `true` |
| `state.keep_all_signatures` | Fetch and keep the signatures of every TFC and PoW block, and never take a proof in their place. Set it before the node first starts on a chain, since signatures it is already without are not fetched later, and do not have all such nodes of a network down together. | `false` |
| `state.network_public_peer_policy` | Protections against hostile peers. Leave it unset. | on |
| `state.network_bind_ip` | The one local IP address the peer port listens on. Linux only: other systems refuse it. | every interface |
| `state.network_seed_recovery_min_ordinary`, `state.network_seed_recall_grace_secs` | An older way to get back to a seed node, for use with `network_public_peer_policy = false`. Leave both unset. | off, 10 |
| `state.bft_payload_mode` | How a proposal's body travels: `"inline"`, `"outlined"` or `"merkle:<32768..1048576>"`. All finalizers of a network must use the same one. | `"inline"` |
| `state.slashforks` | Array of slash forks. See below. | empty |
| `state.disable_shipped_slashforks` | Ignore the slash forks built into the release. See below. | `false`: they apply |
| `lightwalletd.public` | Serve light wallets that are not on this machine | off |
| `lightwalletd.listen_addr` | Address of the light wallet server | port of `network.listen_addr` + 10001 |
| `lightwalletd.ready_port` | Readiness port | port of `network.listen_addr` + 10000 |
| `lightwalletd.plaintext` | Serve without TLS. Allowed only on a loopback `listen_addr`. | off |
| `lightwalletd.tls_cert_file`, `lightwalletd.tls_key_file` | Your own certificate and key | self-signed certificate |
| `lightwalletd.tls_server_name` | Name that clients check | see [gRPC](#grpc-light-wallet-server) |
| `lightwalletd.advertised_port` | Port told to wallet apps when it differs from the listening port | none |
| `stp.listen_addr` | Endpoint for wallet apps and visualizers (STP is the encrypted UDP transport) | port of `network.listen_addr` + 10002 |
| `stp.seed` | Text from which the endpoint's key is derived | random, kept in `crosslink_stp_seed.txt` in the state directory |
| `stp.control_keys` | Clients allowed to control the node: STP address, base64 key or 64 hex characters | empty |
| `rpc.rpc_user`, `rpc.rpc_password`, `rpc.rpc_password_file` | A fixed user name and password for the JSON-RPC server (HTTP Basic). Give the password or the file. | none |
| `rpc.lightwalletd_listen_addr` | Zebra's own light wallet server, plaintext and experimental. It is separate from the `[lightwalletd]` table, which is the one Crosslink wallets use. Leave it unset. | off |
| `network.compact_block_relay` | Zebra's compact block relay | `false` |
| `mempool.reject_shielded_pools` | Shielded pools whose transactions the mempool refuses | empty |
| `consensus.shielded_pool_freeze_heights` | Heights from which shielded pools are frozen. It changes consensus: leave it unset. | none |
| `tracing.log_format` | `"text"` or `"json"` | `"text"` |

Where: `zebra-crosslink/zebra-state/src/config.rs`, `zebra-crosslink/zebrad/src/lightwalletd.rs`, `zebra-crosslink/zebrad/src/crosslink/stp_service.rs`, `zebra-crosslink/zebra-rpc/src/config/rpc.rs`, `zebra-crosslink/zebra-network/src/config.rs`, `zebra-crosslink/zebrad/src/components/mempool/config.rs`, `zebra-crosslink/zebra-consensus/src/config.rs`, `zebra-crosslink/zebrad/src/components/tracing.rs`.

### Slash fork entries

A slash fork terminates finalizers by operator decision and burns bonds delegated to them. Every node of a network must have the same list.

A release can have slash forks built in. They apply together with the ones in `state.slashforks`. To refuse them, set this in `zebrad.toml`:

```toml
[state]
disable_shipped_slashforks = true
```

The node then ignores every built-in slash fork and applies only the ones in `state.slashforks`. To refuse one and keep the others, copy the others there. The node logs a warning at each start while the setting is on.

**Risk:** operators who choose differently end up on different chains. From a slash fork's BFT height, the two sides reject each other's votes. From its activation height, they disagree about which bonds are burned. Choose before either height. To change the setting after your node has passed the activation height, stop it, delete its chain database and sync again. Keep `secret.seed` and every `tenderlink.*` file beside it.

A rule belongs to one chain. Delete the rule that `v23` operators added for the old chain, with `pow_activation_height` 311,040: the new chain starts from genesis with new finalizer identities. Never move it to `[[state.slashforks]]`: the node accepts a rule at that height, and from the rule's BFT height it and the other nodes reject each other's votes. A rule made for the new chain goes in `[[state.slashforks]]`:

| Field | Old | New |
|---|---|---|
| Table | `[[crosslink.slashforks]]` | `[[state.slashforks]]` |
| `pow_activation_height` | above 0 and a multiple of `STAKING_PERIOD`, 10,368 | above 0 and a multiple of `STAKING_PERIOD`, 17,280 |
| `bft_certificate_height` | BFT height from which it takes effect | same |
| `terminated_finalizers` | 64 hex characters (key, byte-reversed) or a 134-character `zfinv1` address | 64 hex characters (identity, byte-reversed). At least 1, at most 4,096, no repeats. |

Encoding of one slash fork, used in a TFC and in the vote namespace: `pow_activation_height` u64 LE ‖ `bft_certificate_height` u64 LE ‖ count u32 LE ‖ 32 bytes per finalizer. Where: `librustzcash/zcash_primitives/src/bft.rs`, `zebra-crosslink/zebra-state/src/config.rs`.

### Ports

| Service | Default port | Protocol | Open it in the firewall |
|---|---|---|---|
| Peers | `state.network_local_port`; unset or 0, a random port from 2,000 to 47,868 at each start | STP over UDP | Yes, after you set it |
| Light wallet readiness | base + 10000, on loopback only | TCP | No |
| Light wallet server | base + 10001 | gRPC over TLS, on TCP (old: plaintext HTTP/2) | Only to serve wallets on other machines |
| Wallet and visualizer endpoint | base + 10002 | STP over UDP (new) | Only to serve wallets on other machines |
| Wallet app JSON-RPC | `127.0.0.1:18237` | HTTP (new, served by the wallet app) | No |

**Peer port.** Set it in `zebrad.toml`, then allow that UDP port in. The number is your choice:

```toml
[state]
network_local_port = 8233
```

The log line `NewNet: Bound to port` shows the port in use. The key and its default are the same on `main`.

**Base.** The base is the port of `network.listen_addr`. It is only a number to count from: the TCP peer network that `listen_addr` belongs to is off unless `network.legacy_network` is on. A `listen_addr` with no port, or none at all, gives base 8233, so the defaults are 18233, 18234 and 18235. On `main`, a config with `network = "Testnet"` and no port had base 18233, and so 28233 and 28234. Deleting that line moves these ports. To keep the old ones, write the port out: `listen_addr = "[::]:18233"`.

**Serving other machines.** The light wallet server and the wallet endpoint listen on loopback unless `lightwalletd.public = true`. `lightwalletd.listen_addr`, `lightwalletd.ready_port` and `stp.listen_addr` replace the defaults. The wallet endpoint can listen on one address only on Linux. On Windows and macOS it listens on every interface, whatever the config says, and logs a warning: anyone who reaches the port can view the chain, and only the keys in `stp.control_keys` can control the node. Close the port in the firewall to keep others from viewing it through your node.

Where: `zebra-crosslink/zebrad/src/commands/start.rs` (`lightwallet_server_listen`), `zebra-crosslink/zebrad/src/crosslink/stp_service.rs` (`default_listen`), `zebra-crosslink/zebra-state/src/new_network.rs`, `zebra-crosslink/zebra-network/src/config.rs`.

### Minimal example

This config joins the network the program was built for, with its built-in peers.

```toml
[state]
cache_dir = "/var/lib/crosslink/state"
seed_file = "/var/lib/crosslink/keys/secret.seed"

[lightwalletd]
public = false
```

## Commands, files on disk and logs

### `zebrad` command line

| Old | New | What to do |
|---|---|---|
| `zebrad migrate-seed` | deleted | Set `state.seed_file` to the seed's path. |
| `zebrad fixup-db-stake`, flag `--fixup-db-stake` | deleted | Delete the call. |
| flag `--headless` | deleted; the parser refuses it | Delete the flag. `zebrad` always runs without a window. |
| Window, built-in wallet, faucet in `zebrad` | separate program `crosslink-wallet` | Run `crosslink-wallet` beside the node. |
| `export-chain` prints counts of TFCs decided after round 0 | those lines are deleted | Stop parsing them. |

These subcommands remain: `copy-state`, `export-chain`, `generate`, `import-chain`, `start`, `tip-height`. `import-chain --keep-identity` keeps the configured node's seed and signing image. Where: `zebra-crosslink/zebrad/src/commands.rs`, `CHAIN_PREFIX.md`.

### Database

| Item | Old | New | Where in the repo |
|---|---|---|---|
| Format, major version | 32 | 42 (`42.0.0`) | `zebra-crosslink/zebra-state/src/constants.rs` |
| Bond column family | `delegation_bond_by_key` | `bond_by_key` | `zebra-crosslink/zebra-state/src/service/finalized_state/` |
| New column families | | `pow_certificate_history`, `finalizer_hot_key_by_id`, `finalizer_hot_key_certificate_by_id_version`, `finalizer_last_conversion_by_key`, `certificate_signatures`, `balance_by_pq_key`, `staking_pool`, `staking_pool_bond_by_key`, `staking_pool_fin_by_key` | same directory |
| Deleted column families | `finalizer_reward_by_key`, `bft_proposal_sigs_by_height`, `tenderlink_wal_by_height` | | same directory |
| Amount in a `bond_by_key` row | the bond's value | an active bond: the amount it was created with. An unbonding bond: the value its unbond fixed | `zebra_db/bond.rs` in the same directory |

An old database is neither opened nor converted. What to do: let the node sync from genesis. A tool that reads RocksDB directly has to use the new directory (`v42`) and names.

A `bft_block_by_height` row is the TFC's encoding, with the digest of its parent's signatures. A `bft_fat_pointer_by_height` row is the fat pointer without its signatures: hash (32), height (8), round (4), bitmap (16). A `block_header_by_height` row ends with the same 60 bytes for a block of version 5 or above. All signatures are in `certificate_signatures`: the key is those 60 bytes, the value is the signatures, lowest position first, each with its scheme tag. A certificate that the node took on a proof has no row there. A node takes certificates on proofs when it syncs from peers that serve them: see [Certificate proofs](#certificate-proofs). A hybrid build never does. Nothing deletes a `certificate_signatures` row.

The value of an active bond, and the unconverted rewards of a finalizer among the first 100 by stake, are held as shares of one pool. No row states them in zats. `getbondinfo` and `getfinalizerrewardbalance` do. To compute them from the database, read three kinds of rows. All numbers are big-endian, and the fields follow each other in this order:

| Column family | Key | Row |
|---|---|---|
| `staking_pool` | empty; there is one row | `total`, `burned_frac`, `shares`, `group_r`, `group_i`, `burned` (u128 each), `unit` u64, `group_n` u32, then two rosters, each a u32 count and that many identities of 32 bytes |
| `staking_pool_bond_by_key` | bond key | `shares` u128, `unit` u64, finalizer identity 32. Active bonds only |
| `staking_pool_fin_by_key` | finalizer identity | `bond_shares` u128, `bank_shares` u128, `bank_zats` u64, `bank_frac` u128, `unit` u64, `line0` u128, `i0` u128, `in_group` 1 byte |

1. Multiply `shares`, `bond_shares`, `bank_shares` and `line0` of a bond or finalizer row by 2^(`unit` of the pool row − `unit` of that row).
2. A bond's value in zats is `shares` × pool `total` / pool `shares` / 2^32, rounded down once at the end.
3. A finalizer's line is `bond_shares` + `bank_shares`. With `in_group` = 1 it is `line0` × pool `group_i` / `i0`, rounded down, and `bank_shares` is the line less `bond_shares`.
4. A finalizer's stake is (line × pool `total` / pool `shares`, rounded down, + `bank_zats` × 2^32 + `bank_frac`) / 2^32, rounded down. For its unconverted rewards, put `bank_shares` in place of the line.

With pool `shares` = 0, a share is worth nothing. Products need 256 bits. These rows hold the state at the newest finalized block, and every block overwrites them. The stakes at each finalized block stay in `aggregated_stakes_by_hash`, under the block's hash. Where: `value_from_rows`, `bank_from_rows` and `stake_from_rows` in `zebra-crosslink/bond-accel/src/share_pool.rs`; `disk_format/bond.rs` in the directory above.

### Certificate proofs

A joining node downloads old TFCs and blocks without the finalizers' signatures. In their place it asks a peer for one running proof of each of two lists: `tfc`, the certificates of the decided TFCs, and `pow`, the certificates in the fat pointers of final PoW blocks. One proof covers its list from the start, and stays at about 280 to 350 KB. The node still downloads and checks every TFC and every block. The `pow` proof covers those certificates alone, and shows nothing about hash work or transactions.

| What | Detail |
|---|---|
| Config | `state.prove_certificates`, `true` unless set. With `false` a node makes no proofs, and still checks, keeps and serves the ones its peers make. A hybrid build neither makes nor uses proofs. |
| Processes | The node starts its own program again as `zebrad certificate-proofs`, once for proving and once for checking, at low priority. If one dies, the node carries on and tries again after a minute. Do not run the subcommand yourself. |
| Files | `certificate_proofs` in `state.cache_dir` holds files named `tfc-<n>` and `pow-<n>`, where `n` is the number of certificates covered. The last 16 proofs and every 1,000th are kept: about 3.5 MB for each 10,000 certificates of a list. |

What to expect on a small machine:

- **Following the chain needs no proving.** Checking a proof takes about 30 ms. A node that proves too slowly still follows both chains, votes and mines. Its own proofs fall behind, so it serves shorter ones.
- **Memory.** The proving process peaked at 1.1 GiB with 3 finalizers and 2.1 GiB with 100. When memory runs out, Linux stops that process before the node.
- **Processor.** Each certificate costs one proof of its signatures, then one step for each list. With 100 finalizers, 67 of them signing, these took 2.9 s and 0.9 s on a 20-thread laptop under Linux. A machine with few cores can fall behind a full roster: for 100 finalizers use 4 or more cores and 8 GB of memory, or set `state.prove_certificates = false`. A network needs at least one node that proves as fast as certificates come.
- **The newest certificates.** A proof ends a little below the tip. A joining node downloads what is past its end with signatures. If a proof should cover a certificate and does not within 20 seconds, the node asks for its signatures, and downloads everything with signatures for 2 minutes.

A fault in the proof system could mislead a joining node about which certificates were signed. Consensus rules do not depend on proofs, and a node that checked the signatures itself is unaffected.

Where: `zebra-crosslink/zebra-state/src/new_network/proof_threads.rs` and `proof_program.rs`, `zebra-crosslink/zebrad/src/certificate_proofs.rs`.

### Files beside the seed

| Old | New | What to do |
|---|---|---|
| `tenderlink.wal`, and `tenderlink.aside` where a slash fork set votes aside | `tenderlink.img`, `tenderlink.journal`, `tenderlink.lock` | Back up and move `secret.seed`, `tenderlink.img`, `tenderlink.journal`, and any `tenderlink.floor` and `tenderlink.aside.*` files together. |

These two files (the signing image) record what the finalizer's key signed. Never delete them to make a stuck node sign: that can make the key sign one height twice, which a slash fork can punish. A node whose seed is missing refuses to create a new seed while either file is there. Where: `FINALIZER_RECOVERY.md`, `tenderlink/src/engine/durable.rs`.

### Chain prefix files (`.zeccltf`)

| Item | Old | New |
|---|---|---|
| Data of a `LOAD_POS` instruction | TFC, fat pointer, then the proposer's chunk signatures and their valid round | TFC, fat pointer. Signatures in an older file are skipped. |
| Data of a `LOAD_POW` instruction | the block, old layout | the block, new layout, then the signatures of its fat pointer |
| Reader and writer source | `zebra-crosslink/zebra-crosslink/src/test_format.rs` (main) | `zebra-crosslink/zebrad/src/crosslink/test_format.rs` |

The blocks and TFCs inside an old file are in the old formats and belong to the old chain. Export new files.

### Log events

Structured log events carry a name such as `bft.vote`. These names were found by a search for single-line log calls, so a name split over several lines can be missing here.

- Added on `dev`: `bft.cosignatures_verified`, `bft.equivocation`, `bft.hot_key_newest`, `bft.hot_key_not_derived`, `bft.pq_stats`, `finalizer.address`, `finalizer.cold_sign_request`, `finalizer.hot_key_certificate`, `finalizer.intent_counter`, `network.evicted`, and the `proofs.` events in the table below.
- Removed from `main`: `bft.` followed by each of `attestation_expired`, `attestation_invalid`, `block_needed`, `certified_proposal_adopted`, `chunk_conflict`, `chunk_out_of_bounds`, `chunks_requested`, `condition`, `decided`, `decision_pending`, `decision_roster`, `empty_roster`, `gossip_batch`, `gossip_send`, `handshake_invalid`, `hole_punch`, `identity`, `inactive_validator`, `invalid_packet`, `listening`, `network_rate`, `own_key_missing`, `packet_tag`, `peer_disconnected`, `peer_protocol_error`, `peer_reconnected`, `peer_status`, `proposal`, `proposal_chunks`, `proposal_equivocation`, `proposal_hash_mismatch`, `proposal_restarted`, `proposal_signature_invalid`, `receive_loop`, `roster`, `roster_capacity_exceeded`, `round_state`, `signature_mismatch`, `signature_valid`, `signed`, `signing_floor`, `timeout`, `unexpected_packet`, `vote`, `vote_counts`, `vote_counts_mismatch`, `vote_equivocation`, `vote_repeated`, `vote_withheld`, `wal_unreadable`, `wal_write_failed`, `zero_stake`.

| Event | When | Fields |
|---|---|---|
| `proofs.extended` | This node made its proof of a list one certificate longer | `chain`, `entries` (certificates covered), `bytes`, `seconds`, and on Linux `peak_mib`, the most memory the proving process has used |
| `proofs.verified` | A peer's proof was checked and is good | `chain`, `entries`, `peer`, `height`, `bytes` |
| `proofs.covered` | This node reached the last certificate that a peer's proof covers, and serves that proof from then on | `chain`, `entry` (counted from 0) |
| `proofs.signatures_received` | Signatures of certificates arrived from a peer | `certificates`, `bytes`: running totals since the node started, 0 until one arrives |

`chain` says which list: the certificates of TFCs, or those in PoW blocks.

| Purpose | Old text | New text |
|---|---|---|
| Finality engine started | `starting tenderlink at BFT height {h} with {n} finalizer(s)` | `starting tenderlink at BFT height {h} (durable image {size} bytes, {mode} payloads)` |
| Wallet endpoint address | | `Crosslink STP address: [ip]:port:<base64>:<base64>` |

What to do: read finality progress from the RPC `get_tfl_recency_status` (field `my_height`) and `get_tfl_final_block_height_and_hash`, in place of removed log events.

`TENDERLINK_*` environment variables in the source are read by tests and benchmarks alone. A node needs none of them.

## JSON-RPC

Where: `zebra-crosslink/zebra-rpc/src/methods.rs`. A method that no table here names is present on both branches under the same name.

### Methods moved to the wallet app

| Method | Old server | New server |
|---|---|---|
| `get_wallet_ufvk` | `zebrad` | `crosslink-wallet` |
| `wallet_basic_send` | `zebrad` | `crosslink-wallet` |
| `wallet_merge_notes` | `zebrad` | `crosslink-wallet` |
| `wallet_spendable_funds` | `zebrad` | `crosslink-wallet` |
| `wallet_staking_action` | `zebrad` | `crosslink-wallet` |
| `wallet_staking_positions` | `zebrad` | `crosslink-wallet` |
| `requestfaucetdonation` | `zebrad` | `crosslink-wallet`, when `[rpc] faucet = true` |

Where: `crosslink-wallet/src/wallet/rpc.rs`. The wallet's server takes HTTP POST with JSON-RPC 1.0 or 2.0 and a body of at most 1 MiB. Its default address is `127.0.0.1:18237` when it runs headless. With a window, it listens when `[rpc] listen` is set. The code shows no authentication, so keep it on loopback. It answers a request with an `Origin` header, which is what a web page sends, with HTTP 403.

| Error code | Meaning |
|---|---|
| `-25` | The wallet action failed; the message says why |
| `-28` | The wallet is starting |
| `-32602` | Bad parameters |
| `-32601` | Unknown method; also `requestfaucetdonation` with the faucet off |
| `-32700` | The body is not JSON |

### Added methods

| Method | Parameters | Result |
|---|---|---|
| `export_bft_evidence` | none | Writes the double votes this node has seen since it started into `bft_evidence` under the state cache directory. Returns the path and the number of bundles. |
| `z_converttex` | a transparent address (public key hash) | The same address in the TEX form of ZIP 320 |

### Changed methods

| Method | Old | New | What to do |
|---|---|---|---|
| `getfinalizerrewardbalance` | parameter: `zfinv1…` address or key | parameter: a `zfin…` address of this network, or the identity as 64 characters of byte-reversed hex | Send the new forms. A bad address gives `invalid finalizer address for {param}: {error}`. The result was the balance alone, a number. Read `balance` from the object `{"balance", "last_conversion"}`. |
| `get_tfl_roster_zats`, `get_tfl_roster_with_addresses` | `finalizer_address` is `zfinv1…` or `null`; `pub_key` is an Ed25519 key | `finalizer_address` is `zfin…` text or `null`; `pub_key` is the finalizer identity | Treat `pub_key` as an opaque ID. It cannot verify a signature. |
| `get_tfl_roster_zec` | `[pub_key, zec]` pairs | same shape; `pub_key` is the identity | Move to `get_tfl_roster_zats`. |
| `get_tfl_fat_pointer_to_bft_chain_tip` | `"signatures": [{"pub_key", "vote_signature"}]` | `"certificate": {"signers", "signatures"}` | See the JSON below. |
| `get_tfl_recency_status` | finalizers named by key and `zfinv1…` | same fields; finalizers named by identity and `zfin…` | Change the address parser. |
| `getblocktemplate` | has `bftinfo`; the fat pointer was part of the header | `bftinfo` deleted; new `fatpointerhistoryroot`; `fatpointerdigest` is the Crosslink digest of that root; the first 60 bytes of `fat_pointer_to_bft_block` are placed after the header, right before the transaction count, and its signatures after the last transaction. The coinbase transaction has version 7. The node gives no template until it has had a peer and has caught up with the chain. Until then it answers with error -10, `Zebra has not synced to the chain tip`. On `main` a test network node gave templates at once. Regtest still does. | Mining software that assembles blocks: see [Block format](#block-format). Treat error -10 as "wait", and ask again. A node that never had a peer never gives a template, so check its peers if the error stays. |
| `getblock` with verbosity 0 | the raw block | the raw block in the new layout, which has no finalizer signatures. The indexer's gRPC sends the same bytes. | Read 60 bytes of fat pointer after the header, then the transaction count. |
| `submitblock`, and `getblocktemplate` in proposal mode | block of at most 100,000 bytes | block of at most 2,000,000 bytes in the new layout, then the signatures of its fat pointer, which do not count toward the limit: lowest position first, each with its scheme tag. Without them the node looks for them among those it has, and holds the block if it finds none. The reply of `submitblock` is `inconclusive` while the node holds the block until its parent or a TFC arrives, and `rejected` for a block over the size limit. | Submit the new layout with the signatures. Treat `inconclusive` as not decided yet. |
| `getblocksubsidy` | one funding stream | `fundingstreams` has two entries, labelled `Electric Coin Company` and `Zcash Community Grants NU6`. The labels come from Zebra; both addresses belong to the test network. `miner` leaves out the staking half. | Read the list, and do not key on the labels. |
| `getblockchaininfo`, `getblock` | `valuePools` has 6 entries | `valuePools` has 7: `transparent`, `sprout`, `sapling`, `orchard`, `lockbox`, `ironwood`, `fdldf`. New field `nsmValueBalance`, the balance of removed funds. Both leave out the staking pools, so `chainSupply` falls when people stake. | Look pools up by `id`. Do not read a fall in `chainSupply` as burned coins. |
| `getblock`, `getrawtransaction`, verbose | | A version 7 transaction has `valuePoolDeltas`: a list of `{"bundleType", "bundleVariant", "value", "valueZat"}`, with types 0 transparent, 1 coinbase, 2 Sapling, 3 Orchard, 4 Ironwood, 5 fee, 6 voluntary removal, and 7 to 9 as in [Action bodies](#action-bodies). A version 7 coinbase has `coinbase`: `{"blockHeight", "blockSubsidy", "blockSubsidyZat", "lockboxDeposits", "coinbaseData"}`. Post-quantum transparent inputs and outputs are in `pqvin` and `pqvout`. | Staking amounts can be read from `valuePoolDeltas`. Decode the raw transaction for the bond key and the finalizer. |
| `sendrawtransaction` | | Bytes after the end of the transaction are refused with code `-22` | Send the exact bytes. |
| any method, with a missing or wrong cookie or password | an empty reply | HTTP status 401 with a JSON-RPC error | Read the status. |
| `getaddresstxids`, `getaddressutxos` | | Refuse a request with more than 10,000 addresses or 100,000 results | Ask for fewer addresses or a shorter range. |
| `getbondinfo` | parameter: the bond key as 64 characters of byte-reversed hex. Result: `amount`, `status`, `last_action_height` | parameter: the bond key as 50 characters of hex in byte order, as `wallet_staking_positions` prints it. Result: the same, or `null` once the bond is withdrawn or burned | Send the new key form. `amount` is the value now for an active bond, and the value that will be paid out for an unbonding one. `status` is 0 active or 1 unbonding. A bond with no record was withdrawn if a withdrawal of it is on the chain, and burned otherwise. |

A roster member as JSON:

```json
{
  "pub_key": "<64 hex characters, identity, byte-reversed>",
  "voting_power": 1000000,
  "txids": [{"txid": "<64 hex characters, byte-reversed>", "zats": 1000000}],
  "finalizer_address": "zfintest1..."
}
```

The roster RPCs return every finalizer with stake at the newest TFC's snapshot, sorted largest first. The voting roster is the first 100 of those that have a usable published hot key and that no slash fork terminated. The JSON does not say which members have a hot key.

A fat pointer as JSON. A node that took the certificate on a proof has no signatures: `signatures` is then empty. In a TFC's `previous_block_fat_ptr`, `signatures_digest` then holds 64 hex characters.

```json
{
  "vote_for_block_without_finalizer_public_key": [0, 0, "... 44 numbers"],
  "certificate": {
    "signers": "<32 hex characters: the 16-byte bitmap>",
    "signatures": [[4, "... 4949 numbers"], "... one array per signer"]
  }
}
```

### Staking requests

`wallet_staking_action` takes one of these objects. Where: `StakingActionRequest` in `librustzcash/zcash_primitives/src/transaction/staking.rs`.

| Old request | New request |
|---|---|
| `{"CreateNewDelegationBond": {"amount_zats", "target_finalizer"}}` | `{"Create": {"amount_zats", "target_finalizer"}}` |
| `{"RetargetDelegationBond": {"bond_key", "target_finalizer"}}` | `{"Redelegate": {"bond_key", "target_finalizer"}}` |
| `{"BeginDelegationUnbonding": {"bond_key"}}` | `{"Unbond": {"bond_key"}}` |
| `{"WithdrawDelegationBond": {"bond_key"}}` | `{"Withdraw": {"bond_key"}}` |
| `{"ConvertFinalizerRewardToDelegationBond": {"amount_zats", "finalizer_key_seed"}}` | `{"ConvertFinalizerReward": {"amount_zats"}}` |
| | `{"ConvertFinalizerRewardSigned": {"amount_zats", "finalizer", "bond_salt", "last_conversion", "finalizer_signature"}}` |
| | `{"PublishHotKey": {"key_version"}}` |
| | `{"PublishHotKeyCertificate": {"certificate"}}` (hex) |

The reply is `{"txid", "kind", "bond_key"}` on both branches.

| Old `kind` | New `kind` |
|---|---|
| `CreateNewDelegationBond` | `Create` |
| `RetargetDelegationBond` | `Redelegate` |
| `BeginDelegationUnbonding` | `Unbond` |
| `WithdrawDelegationBond` | `Withdraw` |
| `ConvertFinalizerRewardToDelegationBond` | `ConvertFinalizerReward` |
| | `PublishHotKey` |

`ConvertFinalizerReward` and `PublishHotKey` need the finalizer node to sign, so the wallet must be connected to it over STP and listed in its `[stp] control_keys`.

To convert rewards with a signature made offline:

1. `getfinalizerrewardbalance` on a node gives `balance` and `last_conversion`.
2. `wallet_prepare_conversion` with `[finalizer address, amount_zats]` on the wallet gives `bond_key` and `bond_salt`.
3. `crosslink-cold-signer convert` signs, with the hot key version the finalizer last published.
4. `wallet_staking_action` with `ConvertFinalizerRewardSigned` sends it: the same finalizer address and amount, the `bond_salt` of step 2, the `last_conversion` of step 1, and the signature file's content.

`wallet_staking_positions` returns `{"active", "finalizer_addresses", "withdrawable"}` on both branches. `dev` adds `burned`, the bonds a slash burned, in the form of `withdrawable`, with the last value the wallet saw. On `main`, `withdrawable` lists every unbonded bond. On `dev`, it lists those the staking calendar lets into the next block, and `unbonding` lists the rest in the same form plus `withdrawable_from`, the first height the calendar allows. On `dev`, the keys of `active` and `finalizer_addresses` are identities, and the addresses are `zfin…` text.

## gRPC (light wallet server)

Service: `cash.z.wallet.sdk.rpc.CompactTxStreamer`. The `.proto` messages and field numbers are the same on both branches. Where: `librustzcash/zcash_client_backend/lightwallet-protocol/walletrpc/service.proto`; server in `zebra-crosslink/zebrad/src/lightwalletd.rs`.

| Item | Old | New | What to do |
|---|---|---|---|
| Transport | plaintext HTTP/2 | TLS, with a self-signed certificate in `lightwallet_server_tls/cert.pem` in the state directory | Trust or pin that certificate, or set `lightwalletd.tls_cert_file` and `tls_key_file`. On one machine you may set `lightwalletd.plaintext = true`. |
| Names in the self-signed certificate | | include `crosslink-node`, `localhost`, `127.0.0.1`, `::1` | Set your client's expected server name to `crosslink-node`. |
| `RequestFaucetDonation` | served | status 12 (`UNIMPLEMENTED`) | Use the wallet app's `requestfaucetdonation`. |
| `GetLightdInfo` on Regtest | chain name `test` | chain name `regtest` | Accept `regtest`. |
| `GetRoster` | records with a 64-byte address signature | records with a 48-byte address | Change the parser, as below. |
| `GetBondInfo` | `bondKey` 32 bytes; `version` meaningful from `FeaturenetUpgrade3` | `bondKey` the 25 bytes of the tagged bond key; `version` always meaningful | Send the new key. Put the 32 bytes of `version` in the `spends` field of the next action on the bond. |

`GetRoster` returns records back to back in `Bytes.data`. One record (`RosterMember::write_to_vec` in `librustzcash/zcash_primitives/src/transaction/staking.rs`):

| Bytes | Old | New |
|---|---|---|
| 32 | finalizer public key | finalizer identity (stored order) |
| 8 | voting power, u64 LE | same |
| 8 | number of entries, u64 LE | same |
| 40 per entry | txid (32) ‖ zats u64 LE | same |
| 1 | 0 = no address, 1 = address follows | same |
| if 1 | 64-byte Ed25519 signature | 48-byte address: K (32) ‖ r (16) |

These limits are the same on both branches: 256 remote connections, 16 per address prefix, 256 addresses per request, 10,000 UTXOs, 10,000 blocks per range, 4 MiB per request. `dev` also limits the exclude list of `GetMempoolTx` to 20,000 entries, and resets a request that has not arrived whole 60 seconds after its headers.

Deleted protocol files: `zebra-crosslink/zebra-crosslink/proto/consensus.proto`, `liveness.proto` and `sync.proto` (all main). The indexer's `indexer.proto` is the same on both branches.

## Wallet app and visualizer feed

| Item | Old | New |
|---|---|---|
| Program | window and wallet inside `zebrad`; sources in `zebra-gui/` and `wallet/` (main) | `crosslink-wallet`, sources in `crosslink-wallet/` |
| Config | part of `zebrad.toml` | `wallet.toml` in `<local data dir>/crosslink-wallet` |
| Link to the node | in process | gRPC for chain data; STP endpoint for the visualizer and node control |

`wallet.toml` keys: `seed_file`; `[server] stp`, `grpc`, `ca_cert`, `tls_server_name`; `[visualizer] enabled`; `[rpc] listen`, `faucet`. An unknown key is refused. A plaintext `http` server is accepted only on loopback. Where: `crosslink-wallet/src/wallet/config.rs`.

The STP endpoint's protocol is defined in `crosslink-visualizer-link/src/lib.rs`: MessagePack, structs written as arrays, `PROTOCOL_VERSION` 2, application protocol `0x6c6e_6b31_c2a7_5d93`. A client sends `Hello` first and drops a peer that answers with another version. Because structs are arrays, field order matters and names do not travel.

Renamed visualizer fields (`crosslink-visualizer-link/src/viz.rs`):

| Old | New | Meaning |
|---|---|---|
| `staking_bonded_pool_balance` | `staking_delegated_pool_balance` | Zats in active bonds |
| `staking_unbonded_pool_balance` | `staking_undelegated_pool_balance` | Zats in bonds that are unbonding |

### Wallet addresses

The same `secret.seed` file, or the same 24-word phrase, gives different keys and addresses than on `main`. The phrase turns into a 64-byte BIP 39 seed. The old wallet used the first 32 bytes of it. The new one uses all 64, as other Zcash wallets do.

- Replace an old address wherever you saved it: `mining.miner_address`, a faucet, a payout list.
- Coins paid on the new chain to an address of the old wallet do not appear in the new wallet.
- With `mining.miner_address` unset, the node mines to the new transparent address of its own `secret.seed`. A wallet app with the same seed shows those coins.

Where: `stuff_from_seed_phrase` in `crosslink-wallet/src/wallet/mod.rs` and in `wallet/src/lib.rs` (main); `default_p2pkh_from_entropy` in `zebra-crosslink/zebrad/src/components/miner.rs`.

## Peer network and transport

An ordinary node operator changes only the config. This section is for crawlers, custom peers and relays.

| Item | Old | New | Where in the repo |
|---|---|---|---|
| STP application ID | one value for every network, `MAGIC2_APP_CROSSLINK` | `MAGIC2_APP_CROSSLINK ^ (network magic as u32 LE, widened to u64)` | `application_id()` in `tenderlink/src/transport.rs` |
| Peer address suffix | `-fCmrBqp` | `ibsdmsFQ` (pqIK3). An address with the old suffix is refused and cannot be converted by editing it. | `zebra-crosslink/peer-networking/src/discovery.rs` |
| `PROTOCOL_VERSION` of peer packets | 1 | 1 | `zebra-crosslink/peer-networking/src/protocol.rs` |
| Capability `1<<1` (`CAPABILITY_BFT_VALID_ROUND`) | sent | deleted | same file |
| Capability `1<<3` (`CAPABILITY_CERTIFICATE_PROOFS`) | | sent: the node reads messages 0x47, 0x49, 0x4B and 0x4D | same file |
| Message `0x47` | | a request for the peer's longest proof of one list: list u8 (0 = TFCs, 1 = PoW blocks), then u32 LE, how many certificates the asker's own proof covers. Only a longer proof is sent in answer. The request goes only to peers with capability `1<<3`. | `zebra-crosslink/zebra-state/src/new_network/proof_sync.rs` |
| Message `0x48` | | the proof: list u8, `n` u32 LE, the BFT or PoW block height of the last certificate u32 LE, a 32-byte root for each full 1,024 of the `n` certificates, a 32-byte line for each of the last `n % 1024`, then the proof to the end of the message | same file |
| Messages `0x4D` and `0x4E` | | a request for the 1,024 lines under one root: list u8, number of the root u32 LE. The answer is the same two fields, then 1,024 lines of 32 bytes. The request goes only to peers with capability `1<<3`. | same file |
| Messages `0x49` and `0x4A` | | a request for decided TFCs without signatures, and the TFCs, each with its 60-byte fat pointer: hash, height, round, bitmap. The request goes only to peers with capability `1<<3`. | `zebra-crosslink/zebra-state/src/new_network/bft_sync.rs` |
| Messages `0x4B` and `0x4C` | | a request for signatures by 60-byte fat pointer, and the fat pointers with their signatures. The request goes only to peers with capability `1<<3`. | `zebra-crosslink/zebra-state/src/new_network/certificate_sync.rs` |
| Block request `0x03` and block chunk `0x02` | | each header ends with one more byte: 1 = the signatures of the block's fat pointer follow the block, 0 = the block alone. The chunk repeats the request's byte, and its offset and size count the signatures. A node that lacks the signatures does not answer a request for them. | `zebra-crosslink/zebra-state/src/new_network.rs` |
| Message `0x42` | each decision is its height, TFC and fat pointer, then its proposal signatures | each decision is its height, its TFC and its fat pointer. The signatures of the first TFC's parent follow that TFC, inside its length; the parent of each later TFC is the fat pointer before it. A node that took a certificate on a proof does not answer `0x41` from that height on. | `zebra-crosslink/zebra-state/src/new_network/bft_sync.rs` |
| `CURRENT_NETWORK_PROTOCOL_VERSION` | 170,169 | 170,210 | `zebra-crosslink/zebra-network/src/constants.rs` |
| Finality message tags | `main`'s own packet format | hello `0xB0`, status `0xB1`, frame `0xB2`, outlined `0xB3`, body request, response and acknowledgement `0xB4`, `0xB5`, `0xB6`; version byte 2 | `tenderlink/src/engine/wire.rs` |

Limits that a crawler or a cluster behind one address can meet (`tenderlink/src/transport.rs`):

| Limit | Value |
|---|---|
| Inbound connections | 64 |
| Outbound connections | 32 |
| Peers in one IPv4 /16 or IPv6 /32 | one eighth of the limit, rounded up |
| Slots kept for finalizers | half |
| Largest message | 4 MiB |
| Exempt addresses | loopback, private, link-local |
| Finality connections (`max_connections`) | `active_roster_max_n + 16` = 116 (`tenderlink/src/engine/runtime.rs`) |

What to do: put finalizers you run in different address groups, or connect them over private addresses.

## Block format

| Part | Old | New |
|---|---|---|
| Header | version, previous hash, Merkle root, commitments, time, difficulty, nonce, Equihash solution, **fat pointer** | version, previous hash, Merkle root, commitments, time, difficulty, nonce, Equihash solution |
| After the header | transaction count, transactions | fat pointer without its signatures, 60 bytes (when the logical version is 5 or more), transaction count, transactions |
| Block hash | SHA-256d over the header with the fat pointer | SHA-256d over the header, ending at the Equihash solution |
| Rust field | `Header.fat_pointer_to_tfc` | `Block.fat_pointer_to_tfc` |

Where: `zebra-crosslink/zebra-chain/src/block/serialize.rs`, `zebra-crosslink/zebra-chain/src/block/header.rs`. The logical version is the header's version field, with its bits reversed first when its upper 16 bits are not zero (see `logical_version()`). Templates use version 6 from the Crosslink activation height and version 4 below it.

`hashBlockCommitments` is BLAKE2b-256 with personalization `ZcashBlockCommit` over: chain history root (32) ‖ authorizing data root (32) ‖ terminator (32).

| Item | Old | New |
|---|---|---|
| Terminator | depends on the upgrade at the height | 32 zero bytes below the Crosslink activation height. From it, the Crosslink digest: BLAKE2b-256 with personalization `ZcashCLHistoryV1` over certificate history root (32) ‖ 32 zero bytes |

The certificate history is a Merkle tree of depth 32 over the fat pointers of the PoW branch. Where: `librustzcash/zcash_primitives/src/bft/fat_pointer_history.rs`.

| Item | Bytes |
|---|---|
| Leaf input (60 bytes) | first 44 bytes of the fat pointer ‖ 16-byte signer bitmap |
| Leaf | BLAKE2b-256, personalization `ZcashCLFPLeafV01`, over the leaf input |
| Node, PoW history | BLAKE2b-256, personalization `ZcashCLPoWFPNode`, over left ‖ right |
| Node, BFT history | BLAKE2b-256, personalization `ZcashCLBFTFPNode`, over left ‖ right |
| Empty leaf | 32 zero bytes |

A null fat pointer adds no leaf. A block that cites the same TFC as its parent carries the same 60 bytes and adds no leaf. A block commits to no signature of its fat pointer: a copy with an invalid one is refused, and the block's hash stays good.

## Fat pointer and TFC formats

### Fat pointer

| Bytes | Old | New |
|---|---|---|
| 32 | TFC hash | same |
| 8 | BFT height, u64 LE | same |
| 4 | round, u32 LE, top bit 1 = precommit | same |
| then | signature count, u16 LE | signer bitmap, 16 bytes |
| then | per signer: Ed25519 key (32) ‖ signature (64) | per set bit, lowest position first: scheme tag (1) ‖ signature |

- Bit `i % 8` of bitmap byte `i / 8`, counted from the least significant bit, is roster position `i`.
- The roster is sorted by stake, largest first; equal stakes by identity, largest first.
- The null fat pointer is 60 zero bytes.
- A signature on this network has tag 4 and 4,949 bytes with its tag. So a fat pointer with its signatures has `60 + 4949 × signers` bytes, and up to 494,960 bytes with 100 signers. In a hybrid build a signature has tag 3 and 2,485 bytes, and a fat pointer up to 248,560. A PoW block has the first 60 bytes only.
- A bit at position 100 or above is refused. `CERTIFICATE_SEATS` is 128.

Where: `FatPointerToTFC` and `Certificate` in `librustzcash/zcash_primitives/src/bft.rs`.

### TFC

| Order | Field | Old | New |
|---|---|---|---|
| 1 | version, u32 LE | by upgrade | 0 (`TFC_VERSION`) |
| 2 | height, u32 LE | height + 1 below version 2, height from version 2 | height, counted from 0 |
| 3 | previous TFC | its fat pointer, old format | 92 bytes of its fat pointer: hash (32), height (8), round (4), bitmap (16), digest of the signatures (32) |
| 4 | `fat_pointer_history_root`, 32 bytes | | always |
| 5 | reserved, u32 LE | 0 | |
| 6 | header count, u32 LE | 4 | σ (see [Other consensus limits](#other-consensus-limits)) |
| 7 | PoW headers | each with its fat pointer | each ends at the Equihash solution |
| 8 | slash fork count, u8, then slash forks | from version 2 | always |
| 9 | `do_not_include_until_bc_height`, u64 LE | from version 2 | always |

- TFC hash = BLAKE3 in keyed mode over these bytes. The digest in field 3 is BLAKE2b-256, personalization `ZcashCLFatPtrSig`, over all tagged signatures in order. The key is the 32-byte output of BLAKE3 key derivation with context `BFT Value ID` over empty input. JSON shows the hash as plain hex, in stored order.
- The signatures of the previous TFC's certificate travel beside the TFC. A proposal's value is the TFC and then those signatures, lowest position first, each with its scheme tag; a finalizer refuses it unless their digest is the one in field 3.
- The finalized PoW block (the snapshot) is the block that the first header names as its previous block.
- The genesis TFC has height 0, round 0 and no signatures. Every node derives it from its own PoW chain.
- A TFC's snapshot is strictly above its parent's snapshot, except in a child of the genesis TFC, which may repeat it.

Where: `TFC` in `librustzcash/zcash_primitives/src/bft.rs`; `TFC_VERSION` and validation in `zebra-crosslink/zebra-state/src/new_network/bft.rs`.

No JSON-RPC method returns a TFC's bytes. Get them from a chain prefix file (`export_chain_prefix` or `zebrad export-chain`), which holds each TFC and the fat pointer that decided it.

### Signature schemes

A key or signature starts with a one-byte scheme tag. Where: `librustzcash/zcash_primitives/src/bft/scheme.rs`.

| Tag | Scheme | Public key bytes, without tag | Signature bytes, without tag | Use |
|---|---|---|---|---|
| 1 | Ed25519 (ZIP 215 rules) | 32 | 64 | engine tests; refused as a hot key on the chain |
| 2 | unused | | | |
| 3 | ML-DSA-44 and Ed25519 together | 1,344 = 1,312 + 32 | 2,484 = 2,420 + 64 | hot keys in hybrid builds only; refused as a hot key by a default build |
| 4 | BLINCS, a hash-based scheme, as commit `226c9583008a50903562e66bcf203bb862a2c3fa` of `github.com/servil-software-factory/blincs` defines it, with trees of 14 and 20 levels | 24 | 4,948 | hot keys: votes, proposals, reward conversion. Cold keys: hot-key certificates |
| 5 | BLINCS as in tag 4, with two trees of 14 levels | 24 | 4,852 | bond keys: every staking action but PublishHotKey. Never a hot or cold key |

In tag 3 the ML-DSA-44 part comes first in both the key and the signature. Every BLINCS signature of tag 4 starts with the bytes `39 14 00 08`, and every one of tag 5 with `39 0e 00 08`, which name its two trees. The chain refuses any others, though BLINCS itself allows more.

## Finalizer identity, address and keys

| Item | Old | New |
|---|---|---|
| Finalizer ID | its Ed25519 public key, 32 bytes | its identity, a 32-byte hash |
| Voting key | the same Ed25519 key | a hot key (tag 4; tag 3 in hybrid builds), published on chain, replaceable |
| Long-lived key | the same Ed25519 key | a cold key (tag 4) |
| Address text | `zfinv1` + 128 base64url characters, 134 in all | Bech32m: `zfin1…` (Mainnet, 90 characters), `zfintest1…` (test networks, 94), `zfinregtest1…` (Regtest, 97) |
| Address bytes | key (32) ‖ Ed25519 signature (64) over `Zcash Crosslink Finalizer Address v1` | K (32) ‖ r (16) |

### Derivation of the identity

All of these are BLAKE3 in key derivation mode: `derive_key(context, input)`, 32-byte output. Where: `librustzcash/zcash_primitives/src/bft/identity.rs`.

| Name | Context string | Input |
|---|---|---|
| K (cold key hash) | `Crosslink cold key v1` | tag 4 ‖ cold public key (25 bytes) |
| c (intent commitment) | `Crosslink intent v1` | r (16 bytes) |
| identity | `Crosslink identity v1` | chain ID (32) ‖ K (32) ‖ c (32) |
| stamp | `Crosslink zfin v2` | chain ID (32) ‖ K (32) ‖ r (16) |

- Chain ID = the genesis block hash in internal byte order, which is the reverse of the hex shown in this file.
- r = the intent secret, 16 bytes. The node searches for one whose stamp starts with 20 zero bits.
- Show an identity as byte-reversed hex, as the RPCs do.

### Reading an address

1. Decode the text as Bech32m. The human-readable part must be `zfintest` on Nightly and Featurenet.
2. The payload must be 49 bytes, and its first byte must be `0x02`.
3. K = payload bytes 1 to 32. r = payload bytes 33 to 48.
4. Compute the stamp. Its first 20 bits must be zero.
5. Compute c, then the identity. Compare it with the `pub_key` of a roster member.

Bech32 libraries that enforce a 90-character limit refuse `zfintest` addresses; turn that limit off. Where: `FinalizerAddress::decode` in `librustzcash/zcash_primitives/src/bft/address.rs`. Test data: `librustzcash/zcash_primitives/src/bft/testdata/zfin_address_kat.py`. Example program: `zebra-crosslink/zebrad/examples/finalizer_address.rs`.

### Keys that a node derives from `secret.seed`

Where: `librustzcash/zcash_primitives/src/bft/hot_key.rs`, `scheme.rs`. All use BLAKE3 key derivation.

| Secret | Context string | Input |
|---|---|---|
| hot seed | `Crosslink hot seed v1` | the 32-byte node secret |
| cold seed | `Crosslink cold seed v1` | the 32-byte node secret |
| BLINCS seed (32 bytes) of the cold key | `Crosslink cold key v1 BLINCS seed` | cold seed |
| BLINCS seed (32 bytes) of hot key version v, tag 4 | `Crosslink hot key v1 BLINCS seed` | tag 4 ‖ `0x00` ‖ v u32 LE ‖ hot seed |
| Ed25519 half of hot key version v, tag 3 | `Crosslink hot key v1 Ed25519` | tag 3 ‖ `0x00` ‖ v u32 LE ‖ hot seed |
| ML-DSA-44 half of hot key version v, tag 3 | `Crosslink hot key v1 ML-DSA-44` | tag 3 ‖ `0x00` ‖ v u32 LE ‖ hot seed |

A node makes its BLINCS keys from the seed again at every start, and keeps them in memory alone. By estimate each takes about a second on a fast laptop, and 3 to 5 seconds on a server with two cores. The node makes two when it starts, on every core. It logs `making the finalizer's cold key and hot key, which takes seconds on every core` first. It makes one more when it first uses another version of its hot key.

To keep the cold key off the node, use the program `crosslink-cold-signer` (`zebra-crosslink/crosslink-cold-signer/src/main.rs`):

```text
crosslink-cold-signer show    REQUEST
crosslink-cold-signer sign    (--cold-seed FILE | --node-secret FILE) --request FILE --response FILE [--yes]
crosslink-cold-signer convert --node-secret FILE --key-version N --chain HEX --bond-key HEX --amount-zats N --last-conversion HEX --signature FILE [--yes]
crosslink-cold-signer address (--cold-seed FILE | --node-secret FILE) --chain HEX --network mainnet|testnet|regtest
```

### Hot-key certificate

The body of a PublishHotKey staking action, 5,072 bytes (6,392 in a hybrid build):

| Bytes | Field |
|---|---|
| 1 | format, 1 |
| 32 | chain ID |
| 8 | key version, u64 LE |
| 1 + 24 | hot key with its tag, 4 (1 + 1,344 with tag 3 in a hybrid build) |
| 1 + 24 | cold key with its tag, 4 |
| 32 | c, the intent commitment |
| 1 + 4,948 | cold signature with its tag, 4, over every byte before it |

- The chain accepts a certificate whose version is higher than the finalizer's hot key in force. Versions may skip.
- The finalizer needs an active bond delegated to it, or unconverted rewards.
- The action is valid at any height from h0, inside or outside a staking day.
- A hot key counts for a BFT height when it is in force at that height's roster snapshot.

## Staking actions and transactions

### Action tags

Where: `librustzcash/zcash_primitives/src/transaction/staking.rs`.

| Tag | Old name | New name | On `dev` | Staking day required |
|---|---|---|---|---|
| 0 | `Null` | `Null` | refused: a transaction with no action has no staking bundle | |
| 1 | `CreateNewDelegationBond` | `Create` | valid | yes |
| 2, 3, 4 | earlier encodings of unbond, withdraw and retarget | | refused | |
| 5 | `ConvertFinalizerRewardToDelegationBond` | `ConvertFinalizerReward` | valid | no |
| 6 | `BeginDelegationUnbonding` | `Unbond` | valid | yes |
| 7 | `WithdrawDelegationBond` | `Withdraw` | valid | yes |
| 8 | `RetargetDelegationBond` | `Redelegate` | valid | no |
| 9 | | `PublishHotKey` | valid | no |

### Action bodies

A staking transaction has version 7, version group `0x8787A320` and the format of ZIP 248: a list of typed bundles and a list of the value each bundle moves. The action is one bundle of type 7, 8 or 9, variant 0. A transaction holds at most one. The three type numbers are provisional.

| Bundle type | Staking pool | Actions |
|---|---|---|
| 7 | delegated | Create, Redelegate, PublishHotKey |
| 8 | undelegated | Unbond, Withdraw |
| 9 | finalizer rewards | ConvertFinalizerReward |

The bundle's effecting data is one tag byte, then the body. Fields in order:

| Action | Body on `dev` | Change from `main`, beside the bond signature | Value entries |
|---|---|---|---|
| Create | bond key 25 ‖ salt 32 ‖ detection tag 32 ‖ target address 48 ‖ amount u64 LE | the bond key was 32 bytes; there was no detection tag; the address was 96 bytes | type 7: −amount |
| Unbond | bond key 25 ‖ spends 32 | the bond key was 32 bytes | none |
| Withdraw | bond key 25 ‖ amount u64 LE ‖ spends 32 | the bond key was 32 bytes | type 8: +amount |
| Redelegate | bond key 25 ‖ from address 48 ‖ to address 48 ‖ spends 32 | the bond key was 32 bytes; each address was 96 bytes | none |
| ConvertFinalizerReward | bond key 25 ‖ salt 32 ‖ detection tag 32 ‖ finalizer identity 32 ‖ amount u64 LE ‖ last conversion 32 ‖ finalizer signature with tag (4,949; 2,485 in a hybrid build) | the bond key was 32 bytes; there was no detection tag; the finalizer field was a key; there was no last conversion; the finalizer signature was 64 bytes with no tag | type 9: +amount, type 7: −amount |
| PublishHotKey | the hot-key certificate | new | none |

The bundle's authorizing data is the two bytes `01 00`, then the bond signature: its tag, 5, and a BLINCS signature of 4,852 bytes, 4,853 bytes in all. On `main` it was a 64-byte Ed25519 signature with no tag. PublishHotKey has no authorizing data. A staking transaction may also hold Ironwood, the fee and voluntary removal; any other bundle beside staking is refused.

- `spends` = the ID of the transaction that created the bond or last acted on it, 32 bytes, always required.
- `last conversion` = the ID of the transaction that last converted this finalizer's rewards, or 32 zero bytes for its first conversion.
- `bond key` = the scheme tag 5, then the 24-byte BLINCS key. A bond key with any other tag is refused. In JSON and RPC it is 50 characters of hex in byte order; on `main` it was 64 characters, byte-reversed.
- `detection tag` = see [Bond keys](#bond-keys). Consensus checks only its length.
- A Create amount is a power of 10, in zats.
- A PublishHotKey has no bond key, no bond signature and no amount. Do not index it as a bond event.
- An address in an action is K ‖ r. Compute the identity from it to link the bond to a finalizer. In JSON it is 96 hex characters.

### Transaction digests

Each is as in ZIP 248. The staking bundle supplies the first two rows. Where: `librustzcash/zcash_primitives/src/transaction/txid.rs` and `sighash_v7.rs`.

| Item | Value |
|---|---|
| Effects digest | BLAKE2b-256, personalization `ZTxIdStakingH_v7`, over the effecting data |
| Authorizing digest | BLAKE2b-256, personalization `ZTxAuthStakeH_v7`, over the authorizing data |
| Root personalization of the transaction ID | `ZcashTxHash_` ‖ consensus branch ID, u32 LE |

Known answers: `librustzcash/zcash_primitives/src/transaction/staking_tests.rs`.

### Bond keys

Each bond has its own key, derived from the wallet's seed. On `main` it was an Ed25519 key. On `dev` it is a BLINCS key with two trees of 14 levels, scheme tag 5 (see [Signature schemes](#signature-schemes)), made from a 32-byte seed. Making one takes tens of milliseconds. Where: `librustzcash/zcash_keys/src/keys/bond.rs`, `BondSigningKey` in `librustzcash/zcash_primitives/src/bft.rs`.

| Step | Old context string | New context string | Input |
|---|---|---|---|
| root = `derive_key` | `Crosslink delegation bond root v1` | `Crosslink bond root v1` | wallet seed ‖ account u32 LE. The wallet seed is the BIP 39 seed: its first 32 bytes on `main`, all 64 on `dev`. |
| signing seed = `derive_key` | `Crosslink delegation bond key v1` (an Ed25519 seed) | `Crosslink bond key v2 BLINCS seed` (a BLINCS seed) | root ‖ target 32 ‖ amount u64 LE ‖ salt 32 |
| viewing key = `derive_key` | | `Crosslink bond viewing key v1` | root |
| detection tag = `derive_key` | | `Crosslink bond tag v1` | viewing key ‖ bond key 25 ‖ target 32 ‖ amount u64 LE ‖ salt 32 |

`target`: on `main` the finalizer's public key. On `dev`, K of the target address for Create, and the finalizer identity for ConvertFinalizerReward. Use the values of the action that created the bond, even after a Redelegate.

Create and ConvertFinalizerReward carry the detection tag. To find a wallet's bonds, compute the tag of each Create and ConvertFinalizerReward on the chain with the wallet's viewing key, and keep those that match: one hash per action. Derive the BLINCS key only for a bond that matched, and check that it gives the bond key the action published. The viewing key finds bonds and cannot sign for them.

### Rewards and bond values

From h2 on, every block pays the staking half of its subsidy. A tenth, rounded down, goes to finalizers and the rest to bonds. On `main`, each block credited whole zats to every bond, by value, and gave what rounding left over to the largest. On `dev`, bonds hold shares of one pool:

- **Value.** A bond is worth its part of the pool, by shares. The value is rounded down to whole zats once, when it is read.
- **Bonds' part.** It is added to the pool, so every bond gains in proportion to its value, whichever finalizer it is delegated to.
- **Finalizers' part.** It goes to the first 100 finalizers by stake (`active_roster_max_n`), counted after the block's staking actions, with or without a hot key. Each gets a part in proportion to its shares: those of its bonds and of its unconverted rewards together. It is added to its unconverted rewards.
- **Unconverted rewards.** Those of the first 100 finalizers are in the pool and earn as a bond does. Those of any other finalizer are kept outside it and earn nothing. Both count as stake.
- **New bond.** Its amount buys shares, rounded down. It can read, and pay out, one zat less than was put in. A bond of 1 zat can count as 0.
- **Unbond.** It fixes the value in whole zats. The bond earns nothing from that block on.

What to do: ask the node for values. To compute them yourself, replay the chain's staking actions and rewards through `SharePool`, with `Options::node()` and `Policy::NODE`. A replay that rounds each block's reward to whole zats drifts from the node. Where: `zebra-crosslink/bond-accel/src/share_pool.rs`; `zebra-crosslink/zebra-state/src/service/staking_pool.rs`.

### Fees

Let `actions` = transparent actions + Ironwood actions + 1 for the staking action. An ordinary staking transaction has 3.

| Item | Old | New | Where in the repo |
|---|---|---|---|
| Least fee that a node relays and mines | 5,000 zats × max(2, `actions`) | 400 zats × max(2, `actions`): 1,200 for an ordinary staking transaction | `MARGINAL_FEE` in `zebra-crosslink/zebra-chain/src/transaction/unmined/zip317.rs` |
| Fee that the wallet app pays | 5,000 zats × max(2, `actions`): 15,000 | 1,000 zats × max(2, `actions`): 3,000 | `marginal_fee` in `librustzcash/zcash_primitives/src/transaction/fees/zip317.rs` |

Pay what the wallet app pays. The transaction states its fee (ZIP 2002). The least fee is relay and mining policy; consensus does not check it.

### Rejections

| Old name | New name |
|---|---|
| `InvalidDelegationBond` | `InvalidBond` (`invalid bond operation: …`) |
| `StakingActionFinalizerAuthorizationInvalid` | `UnauthorizedRewardConversion` |
| | `StakingActionHotKeyCertificateInvalid` |
| | `StaleHotKeyCertificate` |
| | `UnstakedHotKeyCertificate` |
| | `SupersededHotKeyCertificate` |

These names are the same on both branches: `StakingActionBondKeyInvalid`, `StakingActionSignatureInvalid`, `StakingActionAmountInvalid`, `StakingActionAmountNotPowerOf10`, `BondActionConflict`. A target address whose stamp fails gives `staking action names a finalizer address whose work stamp fails on this chain: …`.

## Renamed names

Search your code for the Old column.

| Old | New | Kind |
|---|---|---|
| delegation bond | bond | word in text, types and errors |
| retarget, `bond_retargets` | redelegate, `bond_redelegates` | word, field |
| `staking_bonded` | `staking_delegated` | pool field |
| `staking_unbonded` | `staking_undelegated` | pool field |
| lockbox (of a finalizer) | finalizer rewards | word |
| `zebra-crosslink/zebra-crosslink/` (main) | `zebra-crosslink/zebrad/src/crosslink/` | crate deleted, code moved |
| `zebra-gui/`, `wallet/` (main) | `crosslink-wallet/` | directory |
| peer packet code in `zebra-crosslink/zebra-state/src/new_network.rs` | `zebra-crosslink/peer-networking/` | new crate |

Bond states (`Unbonding`) and the field `unbonded_at` keep their names. So does the `getblocktemplate` key `fat_pointer_to_bft_block`. The Rust types `TFC`, `TFCHash` and `FatPointerToTFC` have those names on both branches, and both keep the aliases `BftBlock`, `BftBlockHash`, `Blake3Hash` and `FatPointerToBftBlock`. `BftHeight64` is a Rust type around a `u64`; the bytes on the wire, on disk and in JSON are those of the plain integer.

## How to verify

You need: BLAKE3, and BLINCS for hot, cold and bond signatures. For a hybrid build's network, ML-DSA-44 (FIPS 204) with a context string and Ed25519 verify hot signatures. In Rust, call the functions in `librustzcash/zcash_primitives/src/bft/` directly: `PublicKey::verify_tagged`, `HotKeyCertificate::check`, `verify_finalizer_reward_conversion`.

### A. A signature by a hot key

Inputs: the hot key, a context string, a message, a signature. Every hot key of a network has one tag: 4, or 3 in hybrid builds.

With tag 4 (a key of 24 bytes and a signature of 4,948 after their tags):

1. Check that the key's tag and the signature's tag are both 4, and check both lengths. Check that the signature after its tag starts with `39 14 00 08`.
2. For a prevote or precommit, the message is the 108 bytes of list C: identity (32) ‖ `info` (44) ‖ vote namespace (32). digest = derive_key(`crosslink_zkp_epoch 2026-12-18 identity v1`, vote namespace ‖ `info`). The BLINCS message is the 32 bytes of BLAKE3 in keyed mode, with digest as the key, over the 32-byte identity. The BLINCS context is `crosslink vote`. Two finalizers may have one hot key, so check each vote with the identity of the seat it is counted for.
3. For anything else, the BLINCS context is the context string and the BLINCS message is the message.
4. Verify the BLINCS signature with the hot key, that context and that message. `blincs-verify` takes all three. BLINCS puts `0x00` ‖ context length (1 byte) ‖ context before the message by itself.

With tag 3 (a key of 1,344 bytes and a signature of 2,484 after their tags):

1. Check that the key's tag and the signature's tag are both 3, and check both lengths.
2. digest = BLAKE3(message), plain mode, 32 bytes.
3. M = `CompositeAlgorithmSignatures2025` (32 bytes) ‖ `Crosslink hot key v1` (20 bytes) ‖ context length (1 byte) ‖ context ‖ digest.
4. Split the key: bytes 0 to 1311 are ML-DSA-44, the last 32 bytes are Ed25519.
5. Split the signature: bytes 0 to 2419 are ML-DSA-44, the last 64 bytes are Ed25519.
6. Verify the Ed25519 signature over M.
7. Verify the ML-DSA-44 signature over M, with `Crosslink hot key v1` as ML-DSA's own context string.
8. Accept only if both verify.

Context strings for hot keys:

| Context string | Signs |
|---|---|
| `Crosslink/BFT/vote/v1` | prevotes and precommits |
| `Crosslink/BFT/proposal/v1` | proposals |
| `Crosslink/BFT/enter/v1` | round entry votes |
| `Crosslink/BFT/hello/v1` | the proof of identity on a connection |
| `Crosslink/reward-conversion/v1` | reward conversions |

The first three also exist with `/cosign` appended, for a co-signature by the finalizer's newer hot key. Where: `tenderlink/src/engine/keys.rs`.

### B. A signature by a cold key (tag 4), and a hot-key certificate

1. Parse the certificate as in [Hot-key certificate](#hot-key-certificate).
2. Check that format is 1 and that the chain ID is your network's genesis hash in internal byte order.
3. message = every certificate byte before the cold signature's tag.
4. Check that the cold signature after its tag starts with `39 14 00 08`.
5. Verify the BLINCS signature with the cold key, the context `Crosslink/hot-key-cert/v1` and that message.
6. K = derive_key(`Crosslink cold key v1`, tagged cold key). identity = derive_key(`Crosslink identity v1`, chain ID ‖ K ‖ c).
7. Record: from this block on, `identity` signs with this hot key, if the version is higher than the recorded one.

### C. One finalizer's vote in a fat pointer

1. Take the fat pointer's first 44 bytes, called `info`. The top bit of its last byte must be 1, which marks a precommit.
2. Read the BFT height from `info` bytes 32 to 39.
3. Get the voting roster of that height (list D).
4. Position `i` is the position of a set bit. Its signature is the n-th in the list when `n` set bits are below it.
5. message (108 bytes) = identity of roster member `i` (32, stored order) ‖ `info` (44) ‖ vote namespace (32).
6. Verify the signature with list A, context `Crosslink/BFT/vote/v1`, and the hot key of member `i`.

Vote namespace of a BFT height: 32 zero bytes when no slash fork has `bft_certificate_height` at or below the height. Otherwise it is plain BLAKE3 over the encodings of those slash forks, concatenated in schedule order. Where: `namespace_for_bft_height` in `zebra-crosslink/zebra-state/src/new_network/bft.rs`.

On `main` a vote was a plain Ed25519 signature over 76 bytes (key 32 ‖ `info` 44), with the namespace appended only when it was not zero.

### D. The voting roster of BFT height h

1. Take the TFC at height h − 1. Its snapshot is the PoW block that its first header names as previous block.
2. Get each finalizer's stake at the end of that PoW block. It is the worth of the active bonds delegated to it and of its unconverted rewards together, rounded down once.
    - From a node: `voting_power` in `get_tfl_roster_zats` gives it for the snapshot of the newest TFC. For any finalized block, read the `aggregated_stakes_by_hash` row in the [database](#database).
    - On your own: replay the staking pool up to that block and call `stakes()`. See [Rewards and bond values](#rewards-and-bond-values).
    - Do not add up `getbondinfo` amounts. Each is already rounded down, so the sum can be too low by up to one zat for each bond.
3. If no finalizer has stake there, use the stakes of height h − 1.
4. Sort by stake, largest first. For equal stakes, the larger identity comes first.
5. Take each finalizer's newest hot key published at or before that PoW block.
6. Remove finalizers with no usable hot key and those that a slash fork in force terminates.
7. Keep the first 100. Position 0 is the largest.

The rule also has a cut at twice the roster size, which matters only when slash forks terminate many finalizers. Where: `VotingRoster` in `zebra-crosslink/zebra-state/src/new_network/bft.rs`; `snapshot_hot_keys` in `zebra-crosslink/zebra-state/src/service/finalized_state/zebra_db/bond.rs`.

### E. A whole TFC and its certificate

1. Parse the TFC. Serialize it again; the bytes must be equal.
2. Compute the TFC hash (see [TFC](#tfc)). It must equal the first 32 bytes of the fat pointer.
3. The fat pointer's height must equal the TFC's height, and its precommit bit must be set.
4. Every set bit must be below the roster's length.
5. Verify each signature with list C. One bad signature makes the certificate invalid.
6. Add up the stake of the signers. Require `3 × signed > 2 × total`, where total is the stake of the voting roster (at most 100 members).
7. Check that the TFC's previous fat pointer names the hash of the TFC below it, and that its 92 bytes are those of the certificate you hold for that TFC. Verify that one the same way.
8. Check the σ headers: each names the one before it, each has valid proof of work.
9. Check `fat_pointer_history_root` against the BFT certificate history through the previous TFC.
10. Stop at the genesis TFC (height 0). It has no signatures. Derive it yourself: its headers are the PoW headers at heights h1 + 1 to h1 + σ.

### F. That a PoW block commits to its fat pointer

1. Compute the certificate history root of the block's branch, with this block's fat pointer included when it differs from its parent's.
2. Compute the Crosslink digest, then `hashBlockCommitments`, as in [Block format](#block-format).
3. Compare it with the header's commitments field.

### G. A bond signature

Applies to Create, Unbond, Withdraw, Redelegate and ConvertFinalizerReward. PublishHotKey has none; use list B for it.

1. Take the bond key and the bond signature from the action.
2. Check that the key's tag and the signature's tag are both 5, that the key is 25 bytes and the signature 4,853, both with their tags, and that the signature after its tag starts with `39 0e 00 08`.
3. Compute ZIP 248's signature digest, sighash variant 0, for the staking bundle's type and variant 0, with an empty signature context and the consensus branch ID `0xc9c6a952`.
4. Verify the BLINCS signature with the bond key, the BLINCS context `Crosslink bond v1` and the 32-byte signature hash as the message.
5. For Unbond, Withdraw and Redelegate, check that `spends` is the bond's last transaction.

On `main` the bond signature was Ed25519 with ZIP 215 rules, over the signature hash with no context string, and a bond key under which an all-zero signature verifies was refused.

Where: `staking_action_signature` in `zebra-crosslink/zebra-consensus/src/transaction/check.rs`; `librustzcash/zcash_primitives/src/transaction/sighash_v7.rs`.

### H. The finalizer's signature in ConvertFinalizerReward

| Item | Old | New |
|---|---|---|
| Message | `Zcash Crosslink Finalizer Reward Conversion v1` ‖ bond key 32 ‖ amount u64 LE | chain ID 32 ‖ finalizer identity 32 ‖ bond key with its tag 25 ‖ amount u64 LE ‖ last conversion 32 (129 bytes) |
| Key | the finalizer's Ed25519 key | the hot key the finalizer last published |
| Verification | plain Ed25519 | list A, context `Crosslink/reward-conversion/v1` |

Verify the bond signature with list G as well.

## Where the ZIP drafts and the code disagree

The drafts are in `crosslink_book/src/zips/`. Follow the code.

Left open as `TODO` in the drafts, and stated in this file from the code: the scheme tags and signature lengths; the size and encoding of the cold key and cold signature; the derivation of the identity; the derivation of the bond secret and its context strings; the hybrid scheme's signed bytes; how a block marks that it carries a fat pointer.

## Zebra 8.0.1: money and consensus

Every rule of NU7 and NU8 holds from block 1. Where: `zebra-crosslink/zebra-chain/src/parameters/network/subsidy.rs` and its `check.rs`; the streams are in `crosslink_default` in `zebra-crosslink/zebrad/src/config.rs`.

| Item | New |
|---|---|
| Block subsidy | 2.08333333 cTAZ, a third of the old one (ZIP 218) |
| Funding streams | 12% to `tmNGjc7LeMadZawmuUJhCPfWb3k19EvpMBy` and 8% to `tmB55gaBchs8a1EgEz65Gw333KLp9reCDCq`, as transparent coinbase outputs. `main` pays 20% to one address |
| Coinbase maturity | A transparent coinbase output can be spent 100 blocks after the block that pays it, about 42 minutes. That covers rewards mined to a transparent address and funding stream outputs. `main` needs 2 blocks. The wallet shows such a reward as `Maturing`, with the blocks left, and shields it by itself after the 100 blocks. A reward mined to a unified address with an Orchard receiver is shielded from the start and has no such wait: the wallet spends it after three confirmations |
| Split of what is left | From h2, half to the miner and half to staking; 90% of the staking half goes to bonds and 10% to finalizers. Below h2 all of it goes to the miner. That is about 1.667 cTAZ to the miner below h2 and 0.833 cTAZ from h2 on, before fees |
| Staking half in the coinbase | A version 7 coinbase states it as a lockbox deposit with identifier 2, which is provisional. No lockbox holds it: leave it out of lockbox balances |
| Transaction fees | 60% is removed from circulation (ZIP 235), as on Mainnet. The rest goes to the miner |
| Voluntary removal of funds | Bundle type 6 (ZIP 233) |
| Burned bonds and burned finalizer rewards | Move from the staking pools to the balance of removed funds at the slash fork's activation height |
| Staking value that no holder owns | Moves to the balance of removed funds in the same block: the fractions of a zat that an unbond or a burn cuts off, and any part of the staking half that no bond or finalizer can receive. With nothing at stake at all, that is the whole staking half |
| Staking pools (delegated, undelegated, finalizer rewards) | Set at the end of every block from what bonds and finalizers are owed. A block that would leave them with more than came in is invalid. The delegated and finalizer rewards pools can hold a few zats more than the sum of the values you read, because each value is rounded down |
| Sapling | Takes no new value, and no coinbase output (ZIP 219) |
| Transactions of version 4 | Refused |

## Unknown or unverified

This file was written from the source. The lists for a [node operator](#node-operator) and a [finalizer operator](#finalizer-operator) were carried out on Nightly on 2026-12-30, on Windows, with a new config and a new seed: the finalizer joined the roster and its votes were counted. Of the steps for leaving, one unbond and one conversion of rewards were mined; the withdrawal and the unbond of a converted bond were not tried. Editing an old config and moving an old seed were not part of that. The other instructions were not carried out step by step.

1. **Release height.** `ESTIMATED_RELEASE_HEIGHT` is 0 on `dev`. A release may set another value.
2. **Syncing by proof.** No sync by these proofs has been carried out on a network. The longest proof measured covers 200 certificates of 100 finalizers with test keys, made under Linux.
3. **Hot keys over RPC.** No RPC or gRPC method that returns a finalizer's hot key was found. Index PublishHotKey actions.
4. **Log event names.** Both lists come from a search of single-line log calls and can miss some.
5. **Wallet RPC access control.** No authentication was seen in `crosslink-wallet/src/wallet/rpc.rs`, and a wallet answered calls that carried no password. No other way in was tried.
6. **BLINCS outside this repository.** No independent implementation was looked for. Use the `blincs-verify` crate that this repository depends on, at the same commit. This repository has no fixed test vectors of BLINCS signatures.
7. **Deploylink.** Its config template, `seed_file` handling and `init.sh` were read. No server was created with the version that names no network.
8. **Docker files.** `zebra-crosslink/docker/` differs between the branches and was not reviewed.
9. **The hand-written `[network.testnet_parameters]` table.** It was put together from `crosslink_default` and the config parser. No node was started with it.
