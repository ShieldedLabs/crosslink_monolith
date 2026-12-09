//! The node's durable wallet and default-finalizer seed. Never replace an unreadable seed.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};

use color_eyre::eyre::{bail, eyre, Result, WrapErr};
use rand::RngCore;

use crate::config::{ZebradConfig, CHAIN_DIRECTORY, OLD_CHAIN_DIRECTORY};

#[cfg(windows)]
mod windows;

const FILE_NAME: &str = "secret.seed";
const SEED_LEN: usize = 32;

#[cfg(test)]
mod tests;

/// Keep the seed locked for the lifetime of the running node.
pub(crate) struct Seed {
    pub(crate) bytes: [u8; SEED_LEN],
    _file: File,
}

/// The final location, independent of the chain database's location and version.
pub(crate) fn path(config: &ZebradConfig) -> Result<PathBuf> {
    #[cfg(cosmo)]
    check_cosmo_host()?;
    let seed = match &config.crosslink.seed_file {
        Some(path) => path.clone(),
        None => {
            let default_cache = zebra_chain::common::default_cache_dir().join(CHAIN_DIRECTORY);
            if normalized(&config.state.cache_dir)? != normalized(&default_cache)? {
                bail!("custom state.cache_dir requires an absolute crosslink.seed_file outside the chain cache; give each node its own seed file");
            }
            dirs::data_local_dir()
                .ok_or_else(|| {
                    eyre!("no local data directory; set crosslink.seed_file explicitly")
                })?
                .join("crosslink")
                .join(CHAIN_DIRECTORY)
                .join(FILE_NAME)
        }
    };
    if !seed.is_absolute() {
        bail!(
            "crosslink.seed_file must be an absolute path: {}",
            seed.display()
        );
    }
    // The default cache's chain suffix is added by config loading. Keep seeds out of
    // the whole cache root, not merely this chain's database subdirectory.
    let cache = if config
        .state
        .cache_dir
        .file_name()
        .is_some_and(|n| n == CHAIN_DIRECTORY)
    {
        config
            .state
            .cache_dir
            .parent()
            .expect("a suffixed cache path has a parent")
    } else {
        &config.state.cache_dir
    };
    let (resolved_seed, resolved_cache) = (normalized(&seed)?, normalized(cache)?);
    #[cfg(unix)]
    let in_cache = resolved_seed.starts_with(&resolved_cache);
    #[cfg(windows)]
    let in_cache = windows::is_within(&resolved_seed, &resolved_cache);
    if in_cache {
        bail!(
            "crosslink.seed_file must be outside the chain cache: {}",
            seed.display()
        );
    }
    #[cfg(target_os = "linux")]
    check_container_volume(&resolved_seed)?;
    Ok(seed)
}

/// Refuse a seed on a container's own filesystem, which is lost with the container. Migrating in
/// a one-off `docker compose run` container would otherwise delete the only copy on the volume.
#[cfg(target_os = "linux")]
fn check_container_volume(seed: &Path) -> Result<()> {
    if !Path::new("/.dockerenv").exists() && !Path::new("/run/.containerenv").exists() {
        return Ok(());
    }
    let Ok(mountinfo) = fs::read_to_string("/proc/self/mountinfo") else {
        return Ok(());
    };
    if mount_point(&mountinfo, seed).is_some_and(|point| point == Path::new("/")) {
        bail!(
            "seed {} would be inside this container and lost with it. Mount a volume at {}, or set crosslink.seed_file to a path on a mounted volume. No seed was changed",
            seed.display(),
            seed.parent().unwrap_or(seed).display()
        );
    }
    Ok(())
}

/// The deepest mount point holding `path`, read from `/proc/self/mountinfo` text.
#[cfg(any(target_os = "linux", test))]
fn mount_point(mountinfo: &str, path: &Path) -> Option<PathBuf> {
    let mut best: Option<PathBuf> = None;
    for line in mountinfo.lines() {
        // The fifth field is the mount point, with spaces escaped as `\040`.
        let Some(point) = line.split(' ').nth(4) else {
            continue;
        };
        let point = PathBuf::from(point.replace("\\040", " "));
        // A later mount at the same point hides the earlier one.
        if path.starts_with(&point)
            && best.as_ref().map_or(true, |b| {
                point.components().count() >= b.components().count()
            })
        {
            best = Some(point);
        }
    }
    best
}

#[cfg(cosmo)]
#[allow(unsafe_code)]
fn check_cosmo_host() -> Result<()> {
    // Cosmopolitan's public host bitmask (libc/dce.h). APE compiles the Unix path;
    // on Windows its mode bits do not create an owner-only DACL.
    const WINDOWS: i32 = 4;
    unsafe extern "C" {
        static __hostos: i32;
    }
    if unsafe { __hostos } & WINDOWS != 0 {
        bail!("secure seed storage on Windows requires a native Windows build; this APE build cannot enforce the seed ACL. No seed was changed");
    }
    Ok(())
}

/// Resolve existing ancestors (including symlinks), even when the final file is absent.
fn normalized(path: &Path) -> io::Result<PathBuf> {
    let absolute = std::path::absolute(path)?;
    let mut clean = PathBuf::new();
    for part in absolute.components() {
        match part {
            Component::ParentDir => {
                clean.pop();
            }
            Component::CurDir => {}
            other => clean.push(other.as_os_str()),
        }
        match fs::canonicalize(&clean) {
            Ok(path) => clean = path,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    Ok(clean)
}

pub(crate) fn legacy_path(config: &ZebradConfig) -> PathBuf {
    config.state.cache_dir.join(FILE_NAME)
}

/// Where this chain's cache was kept under its earlier name, whether or not anything is there.
pub(crate) fn old_cache_path(config: &ZebradConfig) -> Option<PathBuf> {
    let cache = &config.state.cache_dir;
    if !cache.file_name().is_some_and(|n| n == CHAIN_DIRECTORY) {
        return None;
    }
    Some(cache.parent()?.join(OLD_CHAIN_DIRECTORY?))
}

/// Where the release before migration kept the seed.
pub(crate) fn earliest_legacy_path(config: &ZebradConfig) -> PathBuf {
    old_cache_path(config).map_or_else(|| legacy_path(config), |old| old.join(FILE_NAME))
}

/// This chain's cache under its earlier name, while that holds anything for `migrate` to rename.
fn old_cache(config: &ZebradConfig) -> io::Result<Option<PathBuf>> {
    let Some(old) = old_cache_path(config) else {
        return Ok(None);
    };
    match fs::symlink_metadata(&old) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
        Ok(meta) if meta.is_dir() && fs::read_dir(&old)?.next().is_none() => Ok(None),
        Ok(_) => Ok(Some(old)),
    }
}

fn present(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

/// Rename the cache to the chain's current name, first checking everything the seed migration
/// after it checks, so that a refusal leaves both directories as they were.
fn rename_cache(old: &Path, new: &Path, destination: &Path) -> Result<()> {
    let old_seed = old.join(FILE_NAME);
    let legacy = read(&old_seed)
        .wrap_err_with(|| format!("cannot read legacy seed {}; nothing was changed", old_seed.display()))?
        .map(|(_, bytes)| bytes);
    let durable = read(destination)
        .wrap_err_with(|| format!("cannot read seed {}; nothing was changed", destination.display()))?
        .map(|(_, bytes)| bytes);
    match (legacy, durable) {
        (None, None) => bail!(
            "no seed at {} or {}; restore it from backup to {}, then rerun migrate-seed. Migration never generates a seed, and nothing was changed",
            old_seed.display(),
            destination.display(),
            old_seed.display()
        ),
        (Some(a), Some(b)) if a != b => bail!(
            "seed conflict between {} and {}; nothing was changed",
            old_seed.display(),
            destination.display()
        ),
        _ => {}
    }
    match fs::symlink_metadata(new) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err).wrap_err_with(|| format!("cannot inspect {}", new.display())),
        // A command run before migrating may have left an empty directory under the new name.
        Ok(meta) if meta.is_dir() && fs::read_dir(new)?.next().is_none() => fs::remove_dir(new)?,
        Ok(_) => bail!(
            "chain data exists under both {} and {}; move one of them aside, then rerun migrate-seed. Nothing was changed",
            old.display(),
            new.display()
        ),
    }
    fs::rename(old, new).wrap_err_with(|| {
        format!(
            "cannot rename {} to {}; close anything using it, then rerun migrate-seed. Nothing was changed",
            old.display(),
            new.display()
        )
    })?;
    sync_directory(new.parent().expect("a suffixed cache path has a parent"))?;
    Ok(())
}

/// Copy a stopped node's existing durable identity to a new import's seed file.
/// This never initializes the source or overwrites the destination.
pub(crate) fn copy_for_import(config: &ZebradConfig, destination: &Path) -> Result<()> {
    if config.state.state_database_in_use(&config.network.network) {
        bail!("stop the configured node before copying its identity");
    }
    let source = path(config)?;
    if old_cache(config)?.is_some() {
        bail!("run migrate-seed for the configured node before copying its identity");
    }
    match fs::symlink_metadata(legacy_path(config)) {
        Ok(_) => bail!("run migrate-seed for the configured node before copying its identity"),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err).wrap_err("cannot inspect the configured legacy seed"),
    }
    let (file, bytes) = read(&source)?.ok_or_else(|| {
        eyre!(
            "no durable seed at {}; run migrate-seed for a legacy node first",
            source.display()
        )
    })?;
    file.try_lock().wrap_err("configured seed is in use")?;
    write_new(destination, &bytes).wrap_err_with(|| {
        format!(
            "cannot copy seed to {}; destination must be unused",
            destination.display()
        )
    })
}

/// Read exactly one raw seed, refusing symlinks, special files and trailing bytes.
fn read(path: &Path) -> io::Result<Option<(File, [u8; SEED_LEN])>> {
    match fs::symlink_metadata(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
        Ok(meta) if !meta.is_file() => {
            return Err(io::Error::other(
                "seed must be a regular file, not a symlink or directory",
            ))
        }
        Ok(_) => {}
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::{
            Foundation::{GENERIC_READ, GENERIC_WRITE},
            Storage::FileSystem::{READ_CONTROL, WRITE_DAC},
        };
        options.access_mode(GENERIC_READ | GENERIC_WRITE | READ_CONTROL | WRITE_DAC);
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let mut file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() != SEED_LEN as u64 {
        return Err(io::Error::other(
            "seed must be a regular file containing exactly 32 raw bytes",
        ));
    }
    let mut seed = [0; SEED_LEN];
    file.read_exact(&mut seed)?;
    if file.read(&mut [0])? != 0 {
        return Err(io::Error::other("seed has trailing bytes"));
    }
    Ok(Some((file, seed)))
}

fn private_directory(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => return Ok(()),
        Ok(_) => {
            return Err(io::Error::other(
                "seed directory must not be a symlink or file",
            ))
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    if let Some(parent) = path.parent() {
        private_directory(parent)?;
    }
    #[cfg(unix)]
    let result = {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(path)
    };
    #[cfg(windows)]
    let result = windows::create_directory(path);
    match result {
        Ok(()) => sync_directory(
            path.parent()
                .expect("a newly created directory has a parent"),
        ),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => private_directory(path),
        Err(err) => Err(err),
    }
}

#[cfg(unix)]
fn private_file(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

#[cfg(windows)]
use windows::create_file as private_file;

/// Also protect seeds restored manually with permissive file modes.
fn protect(file: &File) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(windows)]
    windows::protect_file(file)?;
    file.sync_all()
}

fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    // Windows publication uses MOVEFILE_WRITE_THROUGH instead.
    #[cfg(windows)]
    let _ = path;
    Ok(())
}

/// Publish a complete, flushed seed without replacing an existing destination.
fn write_new(path: &Path, seed: &[u8; SEED_LEN]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("seed path has no parent"))?;
    private_directory(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if fs::metadata(parent)?.permissions().mode() & 0o022 != 0 {
            return Err(io::Error::other(
                "seed directory must not be writable by other users",
            ));
        }
    }
    let mut temp = tempfile::Builder::new()
        .prefix(".seed-")
        .make_in(parent, private_file)?;
    temp.write_all(seed)?;
    temp.as_file().sync_all()?;
    #[cfg(unix)]
    fs::hard_link(temp.path(), path)?;
    #[cfg(windows)]
    windows::publish(temp.path(), path)?;
    sync_directory(parent)?;
    Ok(())
}

/// Bright red, as the error report's own theme uses, where the terminal shows colour, for what a
/// person must read among the paths.
fn red(config: &ZebradConfig, text: &str) -> String {
    if config.tracing.use_color_stdout_and_stderr() {
        format!("\x1b[91m{text}\x1b[0m")
    } else {
        text.to_owned()
    }
}

const MIGRATION_STEPS: &str = "Stop the old node, back up its seed, then run `zebrad migrate-seed` with the same --config and environment.";

/// Load the durable seed, or initialize one only for a genuinely empty state directory.
pub(crate) fn load(config: &ZebradConfig) -> Result<Seed> {
    let path = path(config)?;
    if let Some(old) = old_cache(config).wrap_err("cannot inspect the chain cache's earlier name")? {
        bail!(
            "{}: {} -> {}, and the chain cache {} -> {}. {} No seed was changed",
            red(config, "seed migration required"),
            old.join(FILE_NAME).display(),
            path.display(),
            old.display(),
            config.state.cache_dir.display(),
            red(config, MIGRATION_STEPS)
        );
    }
    let legacy = legacy_path(config);
    match fs::symlink_metadata(&legacy) {
        Ok(_) => bail!(
            "{}: {} -> {}. {} No seed was changed",
            red(config, "seed migration required"),
            legacy.display(),
            path.display(),
            red(config, MIGRATION_STEPS)
        ),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err).wrap_err_with(|| format!("cannot inspect legacy seed {}", legacy.display())),
    }
    let existing = read(&path).wrap_err_with(|| {
        format!(
            "cannot read seed {}; refusing to replace it",
            path.display()
        )
    })?;
    let (file, bytes) = match existing {
        Some(seed) => seed,
        None => {
            match fs::read_dir(&config.state.cache_dir) {
                Ok(mut entries) => {
                    if entries.next().transpose()?.is_some() {
                        bail!("seed {} is missing but state directory {} is not empty; restore the seed from backup, not a new identity", path.display(), config.state.cache_dir.display());
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(err).wrap_err("cannot inspect state before creating a seed")
                }
            }
            let mut bytes = [0; SEED_LEN];
            rand::thread_rng().fill_bytes(&mut bytes);
            match write_new(&path, &bytes) {
                Ok(()) => {
                    tracing::warn!(seed_file = %path.display(), "Created a new wallet/default-finalizer seed. Back it up securely; chain data cannot recover these keys.")
                }
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => {
                    return Err(err)
                        .wrap_err_with(|| format!("cannot create seed {}", path.display()))
                }
            }
            read(&path)?.ok_or_else(|| {
                eyre!("seed disappeared during initialization: {}", path.display())
            })?
        }
    };
    file.try_lock().wrap_err_with(|| {
        format!(
            "cannot lock seed {}; another node may be using this identity",
            path.display()
        )
    })?;
    protect(&file).wrap_err("cannot restrict seed access to its owner")?;
    Ok(Seed { bytes, _file: file })
}

/// True only for a genuinely new node, which `load` would give a random seed: no seed in
/// either place and no chain state. The GUI asks for a seed phrase to recover first.
pub(crate) fn is_new(config: &ZebradConfig) -> Result<bool> {
    if old_cache(config).map_or(true, |old| old.is_some()) {
        return Ok(false);
    }
    for seed in [legacy_path(config), path(config)?] {
        match fs::symlink_metadata(&seed) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            _ => return Ok(false),
        }
    }
    match fs::read_dir(&config.state.cache_dir) {
        Ok(mut entries) => Ok(entries.next().is_none()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(err) => Err(err).wrap_err("cannot inspect state before creating a seed"),
    }
}

/// Store the seed a person chose for a new node, for `load` to read like any other.
pub(crate) fn create(config: &ZebradConfig, seed: &[u8; SEED_LEN]) -> Result<()> {
    let path = path(config)?;
    write_new(&path, seed).wrap_err_with(|| {
        format!(
            "cannot create seed {}; an existing seed is never replaced",
            path.display()
        )
    })
}

/// What one run of `migrate` did. A run that finds everything in place moves nothing.
pub(crate) struct Migration {
    pub(crate) seed: PathBuf,
    /// Where this run moved the seed from.
    pub(crate) seed_from: Option<PathBuf>,
    /// The chain cache's earlier path, if this run renamed it.
    pub(crate) cache_from: Option<PathBuf>,
}

/// Explicitly rename the chain cache from its earlier name, then migrate the legacy seed.
/// Interrupted runs can be retried; differing files are never overwritten. The caller must
/// have stopped the node before invoking this.
pub(crate) fn migrate(config: &ZebradConfig) -> Result<Migration> {
    let destination = path(config)?;
    let old = old_cache(config).wrap_err("cannot inspect the chain cache's earlier name")?;
    for cache in old.iter().chain([&config.state.cache_dir]) {
        let mut state = config.state.clone();
        state.cache_dir = cache.clone();
        if state.state_database_in_use(&config.network.network) {
            bail!(
                "stop the node using {} before migrating its seed",
                cache.display()
            );
        }
    }
    if let Some(old) = &old {
        rename_cache(old, &config.state.cache_dir, &destination)?;
    }
    let legacy = legacy_path(config);
    let Some((mut source, bytes)) = read(&legacy).wrap_err_with(|| {
        format!(
            "cannot read legacy seed {}; no replacement will be generated",
            legacy.display()
        )
    })?
    else {
        if let Some((file, _)) = read(&destination)? {
            file.try_lock().wrap_err("destination seed is in use")?;
            protect(&file)?;
            return Ok(Migration {
                seed: destination,
                seed_from: None,
                cache_from: old,
            });
        }
        bail!(
            "no seed at {} or {}; migration never generates a seed",
            legacy.display(),
            destination.display()
        );
    };
    source.try_lock().wrap_err("legacy seed is in use")?;
    match write_new(&destination, &bytes) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
        Err(err) => {
            return Err(err).wrap_err_with(|| {
                format!(
                    "cannot create {}; legacy seed preserved",
                    destination.display()
                )
            })
        }
    }
    let (target, copied) =
        read(&destination)?.ok_or_else(|| eyre!("destination seed disappeared"))?;
    target.try_lock().wrap_err("destination seed is in use")?;
    if copied != bytes {
        bail!(
            "seed conflict between {} and {}; neither file was replaced",
            legacy.display(),
            destination.display()
        );
    }
    // Harden an identical destination left by a previous/manual copy before retiring the source.
    protect(&target)?;
    sync_directory(destination.parent().expect("validated absolute seed path"))?;
    // Use the locked handle: Windows byte-range locks reject reads through another handle.
    use std::io::{Seek, SeekFrom};
    source.seek(SeekFrom::Start(0))?;
    let mut current = [0; SEED_LEN];
    source.read_exact(&mut current)?;
    if current != bytes || source.read(&mut [0])? != 0 {
        bail!("legacy seed changed during migration; both files preserved");
    }
    fs::remove_file(&legacy)
        .wrap_err("new seed is safe, but removing the legacy copy failed; rerun migrate-seed")?;
    sync_directory(&config.state.cache_dir)?;
    // A cache renamed by this run was the only one, so the seed came from under its earlier name.
    let seed_from = if old.is_some() {
        earliest_legacy_path(config)
    } else {
        legacy
    };
    Ok(Migration {
        seed: destination,
        seed_from: Some(seed_from),
        cache_from: old,
    })
}
