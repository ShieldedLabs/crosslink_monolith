//! The node's durable wallet and default-finalizer seed. Never replace an unreadable seed.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};

use color_eyre::eyre::{bail, eyre, Result, WrapErr};
use rand::Rng;

use crate::config::{chain_cache_dir, ZebradConfig, CHAIN_DIRECTORY};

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
    let seed = match &config.state.seed_file {
        Some(path) => path.clone(),
        None => {
            let default_cache = chain_cache_dir(&zebra_chain::common::default_cache_dir());
            if normalized(&config.state.cache_dir)? != normalized(&default_cache)? {
                bail!("custom state.cache_dir requires an absolute state.seed_file outside the chain cache; give each node its own seed file");
            }
            dirs::data_local_dir()
                .ok_or_else(|| {
                    eyre!("no local data directory; set state.seed_file explicitly")
                })?
                .join("crosslink")
                .join(CHAIN_DIRECTORY)
                .join(FILE_NAME)
        }
    };
    if !seed.is_absolute() {
        bail!(
            "state.seed_file must be an absolute path: {}",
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
            "state.seed_file must be outside the chain cache: {}",
            seed.display()
        );
    }
    #[cfg(target_os = "linux")]
    check_container_volume(&resolved_seed)?;
    Ok(seed)
}

/// Refuse a seed on a container's own filesystem, which is lost with the container.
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
            "seed {} would be inside this container and lost with it. Mount a volume at {}, or set state.seed_file to a path on a mounted volume. No seed was changed",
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

/// Load the durable seed, or initialize one only for a genuinely empty state directory.
pub(crate) fn load(config: &ZebradConfig) -> Result<Seed> {
    let path = path(config)?;
    let existing = read(&path).wrap_err_with(|| {
        format!(
            "cannot read seed {}; refusing to replace it",
            path.display()
        )
    })?;
    let (file, bytes) = match existing {
        Some(seed) => seed,
        None => {
            // Tenderlink's signing image here records what the missing seed's key signed: restore that
            // seed rather than start a new key beside it.
            let image = zebra_state::new_network::signing_image::image_path_for_seed(&path);
            if zebra_state::new_network::signing_image::has_signed(&image) {
                let journal = image.with_file_name(zebra_state::new_network::signing_image::JOURNAL_FILE_NAME);
                bail!(
                    "seed {} is missing but tenderlink's signing image ({}, {}, or a {}* or {} file beside them) is present; restore the seed from backup, not a new identity",
                    path.display(),
                    image.display(),
                    journal.display(),
                    zebra_state::new_network::signing_image::ASIDE_PREFIX,
                    zebra_state::new_network::signing_image::FLOOR_FILE_NAME,
                );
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
            rand::rng().fill_bytes(&mut bytes);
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
