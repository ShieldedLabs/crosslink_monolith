# Move the seed out of the chain cache

`secret.seed` contains the 32 raw bytes that derive the user wallet and the default
finalizer key. It is not replaceable chain data. These bytes remain unencrypted;
keep a secure backup. Changing the file's location does not change its contents,
wallet addresses, or finalizer derivation. An explicit finalizer-key override is
also unchanged.

## New location

The default is `dirs::data_local_dir()/crosslink/<chain>/secret.seed`:

- Linux: `$XDG_DATA_HOME/crosslink/<chain>/secret.seed`, normally under `~/.local/share`.
- macOS: `~/Library/Application Support/crosslink/<chain>/secret.seed`.
- Native Windows: `%LOCALAPPDATA%\crosslink\<chain>\secret.seed`.

`<chain>` is the same chain directory name used by this build, currently
`crosslink_featurenet_20260929_staking3d` for the featurenet.

Custom state directories and additional node instances require an explicit,
absolute path outside their chain cache:

```toml
[crosslink]
seed_file = "/absolute/private/path/my-node/secret.seed"
```

On Windows, a TOML literal string avoids backslash escaping:

```toml
[crosslink]
seed_file = 'C:\Users\Alice\AppData\Local\crosslink\my-node\secret.seed'
```

Give each independent node a different seed path. A running node holds an
exclusive lock on its seed. Do not bypass this by copying a finalizer's seed into
another running node.

## Existing nodes: explicit migration

1. Stop the old node. Back up its `secret.seed` securely, outside the chain cache.
   Do not put seed bytes or the recovery mnemonic in logs or bug reports.
2. Install the new binary. Keep the existing chain database and configuration.
   For a custom state directory, set `crosslink.seed_file` as above.
3. Run the migration with the same config and environment used by the node:

   ```sh
   zebrad --config /path/to/node.toml migrate-seed
   ```

   If you normally rely on config discovery, use `zebrad migrate-seed` instead.
   Startup never migrates automatically: it exits with migration instructions
   while the legacy cache-local file exists. There is no interactive prompt to
   block a background service.
4. The command reads exactly 32 bytes, creates a protected temporary file beside
   the destination, writes and flushes the bytes, and publishes it without
   overwriting an existing file. Only after verifying and flushing the destination
   does it remove the legacy file. It does not rekey the wallet or rewrite the chain.
5. Start the node using the same configuration as before. Verify your wallet and
   finalizer addresses against your records, and keep your recovery backup.

If migration is interrupted after copying, rerun it. Identical source and
destination contents are accepted; different contents cause an error, with
neither identity overwritten. Missing, unreadable, symlinked, truncated or oversized
source files are not replaced with random bytes. A missing durable seed alongside
non-empty chain state also stops startup: restore the original seed from backup.

New Unix directories are created with mode 0700 and seed files with mode 0600.
Native Windows creation uses a protected DACL granting access to the current user.
Filesystem permissions are not encryption and do not protect against an attacker
who controls the user's account or has administrative privileges.

**APE on Windows is not supported for these seed operations.** Its Unix mode bits
do not provide the required Windows ACL. The node exits without reading or changing
a seed and directs the operator to a native Windows build. Native Windows ACLs
must be exercised on Windows before releasing that build; cross-compilation alone
does not verify filesystem enforcement.

## Importing a chain

An import is a separate node and requires an unused durable seed destination:

```sh
zebrad --config /path/to/node.toml import-chain blocks.zeccltf \
  --seed-file /absolute/private/path/import-node/secret.seed
```

By default it gets a new wallet and default finalizer identity. With
`--keep-identity`, the command copies the configured node's already-migrated seed
and retains its explicit finalizer override, if any. Stop that node first; never
run both finalizers at once. A transport identity configured with
`state.network_identity_seed_string` is separate from the wallet seed.

## Downgrades and database deletion

Older binaries only look for the cache-local `secret.seed`. They may generate a
different seed when that file is absent. Before downgrading, stop the new node and
securely restore the **same original bytes** to the old binary's expected location.
There is no automatic dual-write or symlink compatibility mode. Moving back does
not authorize deleting the durable copy or your recovery backup.

Moving the seed does **not** move the finalizer's BFT write-ahead log. Preserve that
signing history when operating a finalizer; possession of the seed alone does not
make a fresh database safe for resumed voting. Wallet-seed migration is not a
finalizer-state reset procedure.
