//! Durable Crosslink records. Cache reconstruction must never initialize or reset this store.

use std::{fs, io, path::PathBuf};

use rand::RngCore;
use rocksdb::{IteratorMode, Options, WriteBatch, WriteOptions, DB};
use zebra_chain::parameters::Network;

use crate::{
    constants::STATE_DATABASE_KIND, state_database_format_version_in_code, BoxError, Config,
};

#[cfg(test)]
mod tests;

/// The durable schema has its own version, independent of the disposable chain database.
pub(crate) const KIND: &str = "consensus";
pub(crate) const VERSION: u64 = 1;
pub(crate) const META: &str = "crosslink_storage_metadata";
pub(crate) const MANIFEST: &[u8] = b"manifest";
pub(crate) const CACHE_FLOOR: &[u8] = b"cache_floor";
pub(crate) const RETIRED: &[u8] = b"legacy_records_retired";
pub(crate) const COLUMNS: &[&str] = &[
    "bft_block_by_height",
    "bft_fat_pointer_by_height",
    "bft_proposal_sigs_by_height",
    "crosslink_fin",
    "crosslink_bft_dropped",
    "tenderlink_wal_by_height",
    "bft_conflicting_certificates",
    META,
];

fn error(message: impl Into<String>) -> BoxError {
    io::Error::other(message.into()).into()
}

/// Existing durable databases must have the complete schema. Recreating a missing WAL column
/// would turn lost signing history into an apparently fresh node.
pub(crate) fn check_columns(path: &std::path::Path) -> Result<(), BoxError> {
    let columns = DB::list_cf(&Options::default(), path)?;
    if COLUMNS
        .iter()
        .any(|required| !columns.iter().any(|column| column == required))
    {
        return Err(error("durable database is missing a required column; restore the store, do not initialize an empty column"));
    }
    Ok(())
}

/// Configuration used only to open the durable database. It is never ephemeral or subject to
/// the chain database's version cleanup.
pub(crate) fn config(config: &Config) -> Option<Config> {
    config.data_dir.as_ref().map(|path| Config {
        cache_dir: path.clone(),
        data_dir: None,
        ephemeral: false,
        delete_old_database: false,
        ..config.clone()
    })
}

/// Location of the durable consensus database, not the wallet seed.
pub fn path(config: &Config, network: &Network) -> Option<PathBuf> {
    self::config(config).map(|config| config.db_path(KIND, VERSION, network))
}

fn open(path: &std::path::Path, create: bool) -> Result<DB, BoxError> {
    let mut options = Options::default();
    options.create_if_missing(create);
    options.create_missing_column_families(true);
    let mut columns = if path.join("CURRENT").exists() {
        DB::list_cf(&options, path)?
    } else {
        Vec::new()
    };
    for name in COLUMNS {
        if !columns.iter().any(|column| column == name) {
            columns.push((*name).to_owned());
        }
    }
    let columns = crate::service::finalized_state::DiskDb::construct_column_families(
        options.clone(),
        path,
        columns,
    );
    Ok(DB::open_cf_descriptors(&options, path, columns)?)
}

fn manifest(db: &DB) -> Result<Option<Vec<u8>>, BoxError> {
    Ok(db.get_cf(
        db.cf_handle(META).expect("metadata column opened"),
        MANIFEST,
    )?)
}

fn write_manifest(db: &DB, value: &[u8]) -> Result<(), BoxError> {
    let mut batch = WriteBatch::default();
    batch.put_cf(
        db.cf_handle(META).expect("metadata column opened"),
        MANIFEST,
        value,
    );
    let mut options = WriteOptions::default();
    options.set_sync(true);
    db.write_opt(batch, &options)?;
    Ok(())
}

/// Check the manifest before opening a durable store at runtime. Missing/corrupt stores are
/// errors, not empty histories. `identity` binds the store to the configured signing identity.
pub fn prepare(
    config: &Config,
    network: &Network,
    identity: [u8; 32],
    migrate: bool,
    initialize_new: bool,
) -> Result<(), BoxError> {
    let destination = path(config, network).ok_or_else(|| error("state.data_dir is required"))?;
    let cache_path = config.db_path(
        STATE_DATABASE_KIND,
        state_database_format_version_in_code().major,
        network,
    );
    // Opening the primary, not a read-only snapshot, holds RocksDB's exclusive lock throughout
    // migration. A running old node therefore cannot change the source while it is copied.
    let source = if !config.ephemeral && cache_path.join("CURRENT").exists() {
        Some(open(&cache_path, false)?)
    } else {
        None
    };
    let source_manifest = source.as_ref().map(manifest).transpose()?.flatten();
    let exists = destination.join("CURRENT").exists();
    if !exists && source_manifest.is_some() {
        return Err(error("durable data is missing for an already migrated cache; restore data_dir from backup. The cache's old signing records are not a recovery copy"));
    }
    if !exists && ((!migrate && source.is_some()) || (source.is_none() && !initialize_new)) {
        return Err(error("durable data requires explicit initialization: stop the node and run migrate-data; restore existing durable data rather than creating a replacement"));
    }
    let parent = destination.parent().expect("durable database has a parent");
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(parent)?;
    // This also covers an external seed path: its protection does not protect data_dir.
    // Do not follow a consensus-directory symlink back into the disposable cache.
    let root = config.data_dir.as_ref().expect("validated data_dir");
    let mut directory = match fs::symlink_metadata(&destination) {
        Ok(_) => destination.as_path(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => parent,
        Err(error) => return Err(error.into()),
    };
    loop {
        let metadata = fs::symlink_metadata(directory)?;
        if directory != root && metadata.file_type().is_symlink() {
            return Err(error("durable consensus directories must not be symlinks"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if fs::metadata(directory)?.permissions().mode() & 0o022 != 0 {
                return Err(error(
                    "durable data directories must not be writable by other users",
                ));
            }
        }
        if directory == root {
            break;
        }
        directory = directory.parent().expect("database is beneath data_dir");
    }
    if exists {
        check_columns(&destination)?;
    }
    let target = open(&destination, !exists)?;
    if let Some(stored) = manifest(&target)? {
        if stored.len() != 68 || &stored[..4] != b"CLD1" || stored[4..36] != identity {
            return Err(error("durable store version or signing identity does not match; no records were replaced"));
        }
        if let Some(source_manifest) = source_manifest {
            if source_manifest != stored {
                return Err(error("cache belongs to a different durable store; use an empty cache or restore the matching data_dir"));
            }
        } else if let Some(source) = &source {
            if legacy_cache_floor(source)?.is_none() && !has_records(source)? {
                // A crash can leave the new cache database openable but not yet bound.
                // It contains nothing to migrate; bind it without touching durable history.
                write_manifest(source, &stored)?;
                retire_records(source, &target)?;
            } else {
                if !migrate {
                    return Err(error("cache is not bound to this durable store; run migrate-data before starting"));
                }
                verify_copy(source, &target)?;
                if legacy_cache_floor(source)?
                    != target.get_cf(
                        target.cf_handle(META).expect("metadata column"),
                        CACHE_FLOOR,
                    )?
                {
                    return Err(error(
                        "legacy cache advanced during interrupted migration; source preserved",
                    ));
                }
                write_manifest(source, &stored)?;
            }
        }
        if let Some(source) = &source {
            if let Some(cache_floor) = legacy_cache_floor(source)? {
                let floor = target
                    .get_cf(
                        target.cf_handle(META).expect("metadata column"),
                        CACHE_FLOOR,
                    )?
                    .ok_or_else(|| error("durable cache checkpoint is missing"))?;
                // FinMarker heights are four-byte big-endian; comparison preserves height order.
                if floor.len() != cache_floor.len()
                    || cache_floor[..4] > floor[..4]
                    || (cache_floor[..4] == floor[..4] && cache_floor != floor)
                {
                    return Err(error("cache advanced beyond or conflicts with its durable checkpoint; an older binary or stale backup may have been used"));
                }
            }
            let retired = source
                .get_cf(source.cf_handle(META).expect("metadata column"), RETIRED)?
                .as_deref()
                == Some(&[1]);
            if !retired {
                if !migrate {
                    return Err(error(
                        "migration cleanup is incomplete; rerun migrate-data before starting",
                    ));
                }
                retire_records(source, &target)?;
            } else if has_records(source)? {
                return Err(error("legacy consensus records reappeared in a migrated cache; an older binary may have signed. Stop and recover the signing history manually"));
            }
        }
        return Ok(());
    }
    if exists && !migrate {
        return Err(error(
            "durable migration is incomplete; rerun migrate-data. Signing is disabled",
        ));
    }
    if source_manifest.is_some() {
        return Err(error("durable manifest is missing from a previously migrated store; restore it from backup, not stale cache records"));
    }
    if let Some(source) = &source {
        copy_records(source, &target)?;
        verify_copy(source, &target)?;
        // Zebra's committed tip is also a local fork-choice promise, even when it is ahead
        // of protocol fin. Preserve it before the ready manifest acknowledges migration.
        if let Some(marker) = legacy_cache_floor(source)? {
            let meta = target.cf_handle(META).expect("metadata column opened");
            if target
                .get_cf(meta, CACHE_FLOOR)?
                .is_some_and(|previous| previous != marker)
            {
                return Err(error(
                    "committed tip changed during interrupted migration; source preserved",
                ));
            }
            let mut options = WriteOptions::default();
            options.set_sync(true);
            target.put_cf_opt(meta, CACHE_FLOOR, marker, &options)?;
        }
    } else if !initialize_new {
        return Err(error("no legacy database to migrate; use --initialize-new-node only for an identity that has never signed"));
    } else if has_records(&target)?
        || target
            .get_cf(
                target.cf_handle(META).expect("metadata column"),
                CACHE_FLOOR,
            )?
            .is_some()
    {
        return Err(error(
            "cannot initialize a new identity over existing durable records",
        ));
    }
    let mut stored = [0u8; 68];
    stored[..4].copy_from_slice(b"CLD1");
    stored[4..36].copy_from_slice(&identity);
    rand::thread_rng().fill_bytes(&mut stored[36..]);
    write_manifest(&target, &stored)?;
    // Persist directory entries before acknowledging migration in the source database.
    #[cfg(unix)]
    {
        let data = config.data_dir.as_ref().expect("validated data_dir");
        let mut directory = destination.as_path();
        loop {
            fs::File::open(directory)?.sync_all()?;
            if directory == data {
                break;
            }
            directory = directory
                .parent()
                .expect("database path is beneath data_dir");
        }
    }
    if let Some(source) = &source {
        write_manifest(source, &stored)?;
        retire_records(source, &target)?;
    }
    Ok(())
}

fn has_records(db: &DB) -> Result<bool, BoxError> {
    for name in COLUMNS.iter().filter(|name| **name != META) {
        if db
            .iterator_cf(
                db.cf_handle(name).expect("consensus column"),
                IteratorMode::Start,
            )
            .next()
            .transpose()?
            .is_some()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn legacy_cache_floor(source: &DB) -> Result<Option<Vec<u8>>, BoxError> {
    use crate::service::finalized_state::disk_format::{block::HEIGHT_DISK_BYTES, fin::FinMarker};
    use crate::{FromDisk, IntoDisk};
    let Some(cf) = source.cf_handle("hash_by_height") else {
        return Ok(None);
    };
    let Some(row) = source.iterator_cf(cf, IteratorMode::End).next() else {
        return Ok(None);
    };
    let (height, hash) = row?;
    if height.len() != HEIGHT_DISK_BYTES || hash.len() != 32 {
        return Err(error("invalid committed tip in migration source"));
    }
    Ok(Some(
        FinMarker {
            height: zebra_chain::block::Height::from_bytes(height),
            hash: zebra_chain::block::Hash::from_bytes(hash),
        }
        .as_bytes()
        .to_vec(),
    ))
}

/// Retire only verified copies after the destination and binding are durable. A crash in this
/// cleanup is retryable; a newly written legacy vote is a conflict, never something to erase.
fn retire_records(source: &DB, target: &DB) -> Result<(), BoxError> {
    let mut options = WriteOptions::default();
    options.set_sync(true);
    for name in COLUMNS.iter().filter(|name| **name != META) {
        let src = source.cf_handle(name).expect("source column");
        let dst = target.cf_handle(name).expect("destination column");
        let mut batch = WriteBatch::default();
        for row in source.iterator_cf(src, IteratorMode::Start) {
            let (key, value) = row?;
            if target.get_cf(dst, &key)?.as_deref() != Some(value.as_ref()) {
                return Err(error(format!(
                    "legacy record changed in {name}; refusing to remove it"
                )));
            }
            batch.delete_cf(src, key);
            if batch.size_in_bytes() >= 1024 * 1024 {
                source.write_opt(batch, &options)?;
                batch = WriteBatch::default();
            }
        }
        source.write_opt(batch, &options)?;
    }
    source.put_cf_opt(
        source.cf_handle(META).expect("metadata column"),
        RETIRED,
        [1],
        &options,
    )?;
    Ok(())
}

fn copy_records(source: &DB, target: &DB) -> Result<(), BoxError> {
    let mut options = WriteOptions::default();
    options.set_sync(true);
    for name in COLUMNS.iter().filter(|name| **name != META) {
        let src = source.cf_handle(name).expect("source column opened");
        let dst = target.cf_handle(name).expect("destination column opened");
        let mut batch = WriteBatch::default();
        for row in source.iterator_cf(src, IteratorMode::Start) {
            let (key, value) = row?;
            if let Some(existing) = target.get_cf(dst, &key)? {
                if existing != value.as_ref() {
                    return Err(error(format!(
                        "migration conflict in {name}; neither record was replaced"
                    )));
                }
            } else {
                batch.put_cf(dst, key, value);
            }
            if batch.size_in_bytes() >= 1024 * 1024 {
                target.write_opt(batch, &options)?;
                batch = WriteBatch::default();
            }
        }
        target.write_opt(batch, &options)?;
    }
    Ok(())
}

fn verify_copy(source: &DB, target: &DB) -> Result<(), BoxError> {
    for name in COLUMNS.iter().filter(|name| **name != META) {
        let src = source.cf_handle(name).expect("source column opened");
        let dst = target.cf_handle(name).expect("destination column opened");
        let mut a = source.iterator_cf(src, IteratorMode::Start);
        let mut b = target.iterator_cf(dst, IteratorMode::Start);
        loop {
            match (a.next().transpose()?, b.next().transpose()?) {
                (None, None) => break,
                (Some(a), Some(b)) if a == b => {}
                _ => {
                    return Err(error(format!(
                        "migration verification failed in {name}; source preserved"
                    )))
                }
            }
        }
    }
    Ok(())
}
