# Storage and recovery

Crosslink separates downloadable chain state from the records a node must remember.
Stop the node before moving or deleting either directory.

## Directories

`state.cache_dir` holds the PoW chain, derived indexes and non-finalized block backups.
Configuration loading appends the build's chain name to this path, as before.
Explicit chain exports and managed binary downloads also remain under this directory;
save exports you want to keep before cleaning it. Peer caches, logs and RPC cookies
retain their existing independent settings.

`state.data_dir` holds the seed and a separate consensus database. The database keeps:

- accepted BFT decisions and their certificates;
- the finalizer's votes, proposals and consensus locks;
- conflicting-certificate evidence;
- local finality, dropped-BFT status and the irreversible PoW commit checkpoint;
- an identity/network binding and a store-generation identifier.

The default data directory is `dirs::data_local_dir()/crosslink/<chain>`: normally
`~/.local/share/crosslink/<chain>` on Linux. Unlike the cache setting, an explicit
data directory is used exactly as supplied. Custom cache roots require an explicit
data directory or seed path. Each independent node needs its own durable directory.

```toml
[state]
cache_dir = "/fast-disk/crosslink-cache"
data_dir = "/backed-up/crosslink-node"
```

The default seed is `data_dir/secret.seed`. `crosslink.seed_file` can still name a
separate absolute path; include that file in backups too. For compatibility with the
seed-only release, an explicit seed path supplies its parent as the default data
directory when `state.data_dir` is unset. Cache and data paths must not be nested.

Seed bytes remain unencrypted. New Unix seed files have mode 0600 and newly created
private directories have mode 0700. Permissions do not protect against someone who
controls your account or the machine.

## Upgrade an existing node

1. Stop the node and back up its seed and current state. Do not change finalizer-key
   overrides or chain settings during migration.
2. Configure the durable directory if using a custom cache root. If managed zcashd
   stores its wallet under the cache, move its entire data directory manually while
   stopped and set `zcashd_compat.zcashd_datadir` outside the cache. Command-line
   `-datadir` overrides are checked too; Crosslink does not move zcashd wallets.
3. Run `zebrad --config /path/to/node.toml migrate-data` with the node's usual
   configuration and environment. This also migrates a legacy cache-local seed.
4. Start the node with that same configuration. Verify its wallet/finalizer identity.

Migration copies only the durable records, not a second full chain database. It
holds the source database lock, copies records in bounded batches, compares both
stores, flushes the destination, and records completion. An incomplete copy cannot
be used for voting. Rerunning the command resumes matching copies; conflicting
records stop migration without replacing them.
After verification it retires the copied records from the cache, leaving the chain
data in place. Interrupted cleanup is retryable. Consensus records reappearing in a
fully migrated cache cause an error rather than silently ignoring an older binary's votes.

`migrate-seed` remains available but moves only the seed: it does not complete the
consensus-store migration. Ordinary startup never migrates existing chain state.

## Rebuild the cache

After migration, retain the **entire current data directory**, not just its seed.
On restart with an empty cache, Crosslink downloads/replays the chain and restores
its accepted BFT history. Voting remains held until it has recovered its remembered
fork-choice checkpoint and can resume at or beyond its last signed BFT height.
At that height it restores the recorded votes and locks. Once these checks pass,
voting resumes automatically; peer claims alone cannot release the gate.

The newest signing record is retained even when older records are pruned. Its height
prevents a cache rebuild from signing again at heights whose records were pruned.
The remembered dropped-BFT state also survives cache deletion: cache cleanup is not
an instruction to rejoin BFT after the node deliberately stopped following it.

Missing, incomplete or mismatched durable data stops startup. The cache is bound to
its durable store, so it cannot silently create a replacement or serve as a backup
of old signing records. Restore the correct store rather than regenerating keys.

If both directories are gone, there is no reliable way to distinguish a lost node
from a fresh installation. Backups remain essential. A backup from before later
votes were signed is not a safe replacement for the latest signing history; this
implementation has no external anti-rollback service.

`migrate-data --initialize-new-node` is an explicit assertion that an existing seed
with no legacy database has **never signed**. It can finish an interrupted first
initialization. Never use it to bypass missing signing history. To create a genuinely
different node, choose unused data/cache paths and let it generate a new seed.

## Imports, backups and older binaries

`import-chain FILE --data-dir /unused/node-data` creates a fresh identity. An unused
`--seed-file` remains an alternative. `--keep-identity` instead reuses the configured
node's complete durable store and existing seed; stop that node first. Copying only
its seed to another directory is not a supported finalizer migration.

Back up the data directory while the node is stopped, or with a database-consistent
backup mechanism. Do not run two copies of a finalizer identity. Seed and database
locks protect concurrent use of the same local files, not independent copies on
other machines.

Do not downgrade a migrated node to a binary that writes consensus records into the
chain cache. There is no dual-write compatibility mode.

## Platform status

This change targets Linux first. Native Windows and macOS need runtime validation
before release on those platforms. APE on Windows refuses seed operations because
its Unix permission bits cannot enforce the required Windows ACLs.
