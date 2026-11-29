//! The node's durable wallet and default-finalizer seed. Never replace an unreadable seed.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};

use color_eyre::eyre::{bail, eyre, Result, WrapErr};
use rand::RngCore;

use crate::config::{ZebradConfig, CHAIN_DIRECTORY};

#[cfg(windows)]
mod windows;

const FILE_NAME: &str = "secret.seed";
const SEED_LEN: usize = 32;

#[cfg(test)]
mod tests;

/// Keep the seed locked for the lifetime of the running node.
pub(crate) struct Seed {
    pub(crate) bytes: [u8; SEED_LEN],
    pub(crate) created: bool,
    _file: File,
}

/// Resolve durable storage once for all commands, including read-only state utilities.
pub(crate) fn configure(config: &mut ZebradConfig) -> Result<()> {
    let data = data_path(config)?;
    if !data.is_absolute() {
        bail!("state.data_dir must be absolute");
    }
    let mut check = config.clone();
    check.crosslink.seed_file = Some(data.join(FILE_NAME));
    path(&check)?;
    let data_normalized = normalized(&data)?;
    let cache_normalized = normalized(&config.state.cache_dir)?;
    #[cfg(unix)]
    let nested = cache_normalized.starts_with(&data_normalized);
    #[cfg(windows)]
    let nested = windows::is_within(&cache_normalized, &data_normalized);
    if nested {
        bail!("state.cache_dir and state.data_dir must be disjoint, not nested");
    }
    config.state.data_dir = Some(data);
    path(config)?;
    Ok(())
}

fn data_path(config: &ZebradConfig) -> Result<PathBuf> {
    if let Some(path) = &config.state.data_dir {
        return Ok(path.clone());
    }
    // Preserve explicit seed paths from the seed-only release: their parent becomes the
    // default durable root. An explicit data_dir can instead keep the seed elsewhere.
    if let Some(path) = &config.crosslink.seed_file {
        return path
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| eyre!("seed has no parent"));
    }
    let default_cache = zebra_chain::common::default_cache_dir().join(CHAIN_DIRECTORY);
    if normalized(&config.state.cache_dir)? != normalized(&default_cache)? {
        bail!("custom state.cache_dir requires an absolute state.data_dir (or crosslink.seed_file); give each node its own durable directory");
    }
    Ok(dirs::data_local_dir()
        .ok_or_else(|| eyre!("set state.data_dir explicitly"))?
        .join("crosslink")
        .join(CHAIN_DIRECTORY))
}

/// A non-secret binding for the wallet, configured finalizer identity, and network.
pub(crate) fn identity(config: &ZebradConfig, bytes: &[u8; SEED_LEN]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(b"Crosslink durable identity v1");
    hash.update(bytes);
    hash.update(config.network.network.genesis_hash().0);
    hash.update(CHAIN_DIRECTORY.as_bytes());
    if let Some(explicit) = &config.crosslink.explicit_bft_key_seed {
        hash.update([1]);
        hash.update(explicit.as_bytes());
    } else {
        hash.update([0]);
    }
    hash.finalize().into()
}

/// Do not let the optional zcashd wallet live in a directory advertised as disposable.
pub(crate) fn validate_zcashd(config: &ZebradConfig) -> Result<()> {
    if config.zcashd_compat.enabled && config.zcashd_compat.manage_zcashd {
        let dir = crate::components::zcashd_compat::effective_zcashd_datadir(
            &config.zcashd_compat,
            &config.state.cache_dir,
        );
        let dir = crate::components::zcashd_compat::resolve_zcashd_datadir_path(
            &dir,
            &config.zcashd_compat.zcashd_extra_args,
        );
        let mut check = config.clone();
        check.crosslink.seed_file = Some(dir.join("wallet.dat"));
        path(&check).wrap_err("zcashd data must be outside the chain cache; set zcashd_compat.zcashd_datadir and move it manually while stopped")?;
    }
    Ok(())
}

/// The final location, independent of the chain database's location and version.
pub(crate) fn path(config: &ZebradConfig) -> Result<PathBuf> {
    #[cfg(cosmo)]
    check_cosmo_host()?;
    let seed = match &config.crosslink.seed_file {
        Some(path) => path.clone(),
        None => data_path(config)?.join(FILE_NAME),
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
    Ok(seed)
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

/// Load the durable seed, or initialize one only for a genuinely empty state directory.
pub(crate) fn load(config: &ZebradConfig) -> Result<Seed> {
    let path = path(config)?;
    let legacy = legacy_path(config);
    match fs::symlink_metadata(&legacy) {
        Ok(_) => bail!("seed migration required: {} -> {}. Stop the old node, back up its state, then run `zebrad migrate-data` with the same --config and environment. No seed was changed", legacy.display(), path.display()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err).wrap_err_with(|| format!("cannot inspect legacy seed {}", legacy.display())),
    }
    let existing = read(&path).wrap_err_with(|| {
        format!(
            "cannot read seed {}; refusing to replace it",
            path.display()
        )
    })?;
    let created = existing.is_none();
    let (file, bytes) = match existing {
        Some(seed) => seed,
        None => {
            if let Some(data) = &config.state.data_dir {
                if data.join("consensus").exists() {
                    bail!("seed is missing but durable consensus data exists; restore the original seed");
                }
            }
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
    Ok(Seed {
        bytes,
        created,
        _file: file,
    })
}

/// Explicitly migrate the legacy seed. Interrupted copies can be retried; differing files
/// are never overwritten. The caller must have stopped the node before invoking this.
pub(crate) fn migrate(config: &ZebradConfig) -> Result<PathBuf> {
    let destination = path(config)?;
    if config.state.state_database_in_use(&config.network.network) {
        bail!(
            "stop the node using {} before migrating its seed",
            config.state.cache_dir.display()
        );
    }
    let legacy = legacy_path(config);
    let Some((mut source, bytes)) = read(&legacy).wrap_err_with(|| {
        format!(
            "cannot read legacy seed {}; no replacement will be generated",
            legacy.display()
        )
    })?
    else {
        if read(&destination)?.is_some() {
            return Ok(destination);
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
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        target.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(windows)]
    windows::protect_file(&target)?;
    target.sync_all()?;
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
    Ok(destination)
}
