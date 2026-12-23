//! Tenderlink's signing image: the bounded record of what this node's finalizer key signed and may still
//! sign (`tenderlink::engine::durable`), which tenderlink resumes from after a restart instead of signing
//! anything else. It is the node's only signing state.
//!
//! It lives in the seed's directory, not in the chain state: deleting or rebuilding the state, as
//! a resync does, keeps it, and a node run on the same seed finds it. The node holds
//! [`LOCK_FILE_NAME`] there locked while it runs ([`lock`]), which keeps any other node off it.
//!
//! It is two files. [`IMAGE_FILE_NAME`] is a header naming the finalizer key and the image's size,
//! then the image. [`JOURNAL_FILE_NAME`] holds the last replacement: the ranges it changed and
//! their new bytes, under a checksum. A replacement writes and syncs the journal, then writes the
//! ranges into the image in place and syncs that. A crash part way through the journal leaves one
//! that fails its checksum beside the old image; a crash part way through the image leaves the
//! whole journal, which loading applies again. Either way loading finds the whole old image or the
//! whole new one, as `AtomicBlockStore` requires, and a replacement writes only what changed: the
//! image's metadata on most writes, not its three body slots.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

use tenderlink::engine::{atomic::validate_regions, AtomicBlockStore, Error, Result};

/// The image file, in the seed's directory.
pub const IMAGE_FILE_NAME: &str = "tenderlink.img";
/// The journal file, in the seed's directory.
pub const JOURNAL_FILE_NAME: &str = "tenderlink.journal";

/// The lock file, in the seed's directory: the node signing with the image holds it locked. It
/// holds nothing, so neither [`exists`] nor the seed's checks look at it.
pub const LOCK_FILE_NAME: &str = "tenderlink.lock";

/// A finalizer key signs from one image, on one node. Two nodes with one key, or one key resumed
/// from another node's image or from an older copy of its own, can sign two values at a height.
/// [`lock`] refuses a second node on one image; nothing here can refuse a copy of the seed and
/// image run elsewhere, which is the operator's to prevent (FINALIZER_RECOVERY.md).
pub(crate) const ASSUME_ONE_IMAGE_PER_KEY: () = ();

/// Where tenderlink's image lives for the node whose seed is at `seed`.
pub fn image_path_for_seed(seed: &Path) -> PathBuf {
    seed.with_file_name(IMAGE_FILE_NAME)
}

/// Locks the signing image at `image_path` for this node, for as long as the file returned is
/// open: two nodes signing from one image would each sign what the other does not know of, and
/// one key would sign a height twice. Refuses while another node holds it.
///
/// The lock is on a file of its own beside the image, not on the image or the journal. The image
/// is created by renaming a whole file into place, which a lock on the file it replaced would not
/// hold back, and neither exists before the key first signs.
pub fn lock(image_path: &Path) -> io::Result<File> {
    let () = ASSUME_ONE_IMAGE_PER_KEY;
    let path = image_path.with_file_name(LOCK_FILE_NAME);
    let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path)?;
    file.try_lock().map_err(|_| io::Error::other(format!("another node holds {} locked", path.display())))?;
    Ok(file)
}

fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        File::open(dir)?.sync_all()?;
    }
    // Windows has no directory handle to sync; NTFS journals the rename itself.
    #[cfg(windows)]
    let _ = path;
    Ok(())
}

/// Whether the seed whose image would be at `image_path` holds any tenderlink signing state: either
/// file, whatever it holds. Any entry at either path counts, a symlink to nowhere included, and so
/// does a failure to tell: none of them may read as a fresh key.
pub fn exists(image_path: &Path) -> bool {
    let present = |path: &Path| match fs::symlink_metadata(path) {
        Ok(_) => true,
        Err(error) => error.kind() != io::ErrorKind::NotFound,
    };
    present(image_path) || present(&image_path.with_file_name(JOURNAL_FILE_NAME))
}

const IMAGE_MAGIC: [u8; 8] = *b"TLBFTIM\x01";
const JOURNAL_MAGIC: [u8; 8] = *b"TLBFTJN\x01";
const HEADER_LEN: usize = 8 + 32 + 8;
const RANGE_LEN: usize = 8 + 8;
const CHECKSUM_LEN: usize = 32;

fn header(magic: &[u8; 8], key: &[u8; 32], block_size: usize) -> Vec<u8> {
    let size = u64::try_from(block_size).expect("usize fits u64");
    [&magic[..], &key[..], &size.to_le_bytes()].concat()
}

fn journal(key: &[u8; 32], next: &[u8], changed: &[Range<usize>]) -> Vec<u8> {
    let data: usize = changed.iter().map(|range| range.len()).sum();
    let mut bytes = Vec::with_capacity(HEADER_LEN + 4 + changed.len() * RANGE_LEN + data + CHECKSUM_LEN);
    bytes.extend_from_slice(&header(&JOURNAL_MAGIC, key, next.len()));
    let count = u32::try_from(changed.len()).expect("a replacement changes far fewer than 4 billion ranges");
    bytes.extend_from_slice(&count.to_le_bytes());
    for range in changed {
        for end in [range.start, range.end] {
            bytes.extend_from_slice(&u64::try_from(end).expect("usize fits u64").to_le_bytes());
        }
    }
    for range in changed {
        bytes.extend_from_slice(&next[range.clone()]);
    }
    let sum = blake3::hash(&bytes);
    bytes.extend_from_slice(sum.as_bytes());
    bytes
}

/// The ranges and bytes of the journal `bytes`, or `None` when it is torn: shorter than it says,
/// or failing its checksum. Only the last replacement's own write can tear it, and that write had
/// not returned, so the image beside it is the old one. A journal that passes its checksum but is
/// for another key or size, or whose ranges do not fit the image, is corrupt.
fn parse_journal(bytes: &[u8], key: &[u8; 32], block_size: usize) -> Result<Option<Vec<(Range<usize>, Vec<u8>)>>> {
    let read_u64 = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().expect("8 bytes"));
    if bytes.len() < HEADER_LEN + 4 {
        return Ok(None);
    }
    let count = u32::from_le_bytes(bytes[HEADER_LEN..HEADER_LEN + 4].try_into().expect("4 bytes")) as usize; // u32 fits usize
    let Some(table_end) = count.checked_mul(RANGE_LEN).and_then(|table| table.checked_add(HEADER_LEN + 4)) else { return Ok(None) };
    if bytes.len() < table_end {
        return Ok(None);
    }
    let mut ranges = Vec::with_capacity(count);
    let mut data_len: usize = 0;
    for i in 0..count {
        let at = HEADER_LEN + 4 + i * RANGE_LEN;
        let (Ok(start), Ok(end)) = (usize::try_from(read_u64(at)), usize::try_from(read_u64(at + 8))) else { return Ok(None) };
        let Some(len) = end.checked_sub(start) else { return Ok(None) };
        let Some(total) = data_len.checked_add(len) else { return Ok(None) };
        data_len = total;
        ranges.push(start..end);
    }
    let Some(sum_at) = table_end.checked_add(data_len) else { return Ok(None) };
    if bytes.len() < sum_at + CHECKSUM_LEN || bytes[sum_at..sum_at + CHECKSUM_LEN] != blake3::hash(&bytes[..sum_at]).as_bytes()[..] {
        return Ok(None);
    }
    if bytes[..HEADER_LEN] != header(&JOURNAL_MAGIC, key, block_size)[..] {
        return Err(Error::Corrupt);
    }
    let probe = vec![0; block_size];
    if validate_regions(block_size, &probe, &ranges).is_err() {
        return Err(Error::Corrupt);
    }
    let mut at = table_end;
    Ok(Some(ranges.into_iter().map(|range| {
        let data = bytes[at..at + range.len()].to_vec();
        at += range.len();
        (range, data)
    }).collect()))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Part {
    Image,
    Journal,
}

/// The two files, as the store needs them. [`DiskFiles`] keeps them on disk; the tests' model
/// can lose any write not yet synced when it crashes.
pub(crate) trait Files {
    /// The whole of `part`, or `None` when it does not exist.
    fn read(&mut self, part: Part) -> io::Result<Option<Vec<u8>>>;
    /// Writes `bytes` at `at` in `part`, creating it empty first if it does not exist. Not synced.
    fn write_at(&mut self, part: Part, at: u64, bytes: &[u8]) -> io::Result<()>;
    fn set_len(&mut self, part: Part, len: u64) -> io::Result<()>;
    /// Syncs what was written to `part`, and its name in the directory if it was created.
    fn sync(&mut self, part: Part) -> io::Result<()>;
    /// Creates `part` holding `bytes`, synced, so that a crash leaves it absent or whole.
    fn create(&mut self, part: Part, bytes: &[u8]) -> io::Result<()>;
}

/// The image and journal files in a directory.
pub(crate) struct DiskFiles {
    paths: [PathBuf; 2],
    files: [Option<File>; 2],
    created: [bool; 2],
}

impl DiskFiles {
    pub(crate) fn new(image_path: &Path) -> Self {
        DiskFiles {
            paths: [image_path.to_path_buf(), image_path.with_file_name(JOURNAL_FILE_NAME)],
            files: [None, None],
            created: [false, false],
        }
    }

    fn file(&mut self, part: Part, create: bool) -> io::Result<Option<&mut File>> {
        let i = part as usize;
        if self.files[i].is_none() {
            let mut options = OpenOptions::new();
            options.read(true).write(true);
            match options.open(&self.paths[i]) {
                Ok(file) => self.files[i] = Some(file),
                Err(err) if err.kind() == io::ErrorKind::NotFound && create => {
                    self.files[i] = Some(options.create(true).open(&self.paths[i])?);
                    self.created[i] = true;
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(err) => return Err(err),
            }
        }
        Ok(self.files[i].as_mut())
    }
}

impl Files for DiskFiles {
    fn read(&mut self, part: Part) -> io::Result<Option<Vec<u8>>> {
        let Some(file) = self.file(part, false)? else { return Ok(None) };
        let mut bytes = Vec::new();
        file.seek(SeekFrom::Start(0))?;
        file.read_to_end(&mut bytes)?;
        Ok(Some(bytes))
    }

    fn write_at(&mut self, part: Part, at: u64, bytes: &[u8]) -> io::Result<()> {
        let file = self.file(part, true)?.expect("created");
        file.seek(SeekFrom::Start(at))?;
        file.write_all(bytes)
    }

    fn set_len(&mut self, part: Part, len: u64) -> io::Result<()> {
        self.file(part, true)?.expect("created").set_len(len)
    }

    fn sync(&mut self, part: Part) -> io::Result<()> {
        let i = part as usize;
        if let Some(file) = self.files[i].as_mut() {
            file.sync_all()?;
        }
        if self.created[i] {
            sync_directory(&self.paths[i])?;
            self.created[i] = false;
        }
        Ok(())
    }

    fn create(&mut self, part: Part, bytes: &[u8]) -> io::Result<()> {
        let i = part as usize;
        self.files[i] = None;
        let path = &self.paths[i];
        let mut temp_name = path.file_name().expect("a file name").to_owned();
        temp_name.push(".new");
        let temp_path = path.with_file_name(temp_name);
        {
            let mut temp = OpenOptions::new().write(true).create(true).truncate(true).open(&temp_path)?;
            temp.write_all(bytes)?;
            temp.sync_all()?;
        }
        std::fs::rename(&temp_path, path)?;
        sync_directory(path)
    }
}

enum State {
    /// Not loaded: nothing may be replaced until `load` reads what is committed.
    Unknown,
    /// A replacement failed. What reads back from the files then may not be what is on the disk,
    /// so this store neither loads nor replaces again; one opened anew, by a restart, reads them.
    Failed,
    /// There is no image yet.
    Absent,
    /// The image exists. `redo` is a whole journal the image file does not hold all of, left by a
    /// replacement a crash or failure cut short: the next replacement writes it into the image
    /// before its own journal takes the journal's place.
    Present { redo: Option<Vec<(Range<usize>, Vec<u8>)>> },
}

/// Tenderlink's image for one finalizer key, in its two files.
pub(crate) struct SigningImageStore<F: Files> {
    files: F,
    key: [u8; 32],
    block_size: usize,
    state: State,
}

/// The store on disk, at the image path [`image_path_for_seed`] gives.
pub(crate) type SigningImageFile = SigningImageStore<DiskFiles>;

impl SigningImageFile {
    pub(crate) fn open(image_path: &Path, key: [u8; 32], limits: tenderlink::engine::durable::Limits) -> Result<Self> {
        Ok(SigningImageStore::new(DiskFiles::new(image_path), key, tenderlink::engine::durable::image_size(limits)?))
    }
}

impl<F: Files> SigningImageStore<F> {
    pub(crate) fn new(files: F, key: [u8; 32], block_size: usize) -> Self {
        SigningImageStore { files, key, block_size, state: State::Unknown }
    }

    fn write_image_ranges<'a>(&mut self, ranges: impl Iterator<Item = (usize, &'a [u8])>) -> io::Result<()> {
        for (start, bytes) in ranges {
            self.files.write_at(Part::Image, (HEADER_LEN + start) as u64, bytes)?; // usize fits u64
        }
        self.files.sync(Part::Image)
    }

    fn commit(&mut self, next: &[u8], changed: &[Range<usize>], redo: Option<Vec<(Range<usize>, Vec<u8>)>>) -> io::Result<()> {
        if let Some(redo) = redo {
            self.write_image_ranges(redo.iter().map(|(range, bytes)| (range.start, &bytes[..])))?;
        }
        let record = journal(&self.key, next, changed);
        self.files.write_at(Part::Journal, 0, &record)?;
        self.files.set_len(Part::Journal, record.len() as u64)?; // usize fits u64
        self.files.sync(Part::Journal)?;
        self.write_image_ranges(changed.iter().map(|range| (range.start, &next[range.clone()])))
    }
}

impl<F: Files> AtomicBlockStore for SigningImageStore<F> {
    fn block_size(&self) -> usize {
        self.block_size
    }

    fn load(&mut self, block: &mut [u8]) -> Result<bool> {
        if block.len() != self.block_size || matches!(self.state, State::Failed) {
            return Err(Error::Storage);
        }
        self.state = State::Unknown;
        let read = |files: &mut F, part| {
            files.read(part).map_err(|err| {
                tracing::error!("cannot read tenderlink's signing image; signing stops: {err}");
                Error::Storage
            })
        };
        let image = read(&mut self.files, Part::Image)?;
        let journal = read(&mut self.files, Part::Journal)?;
        let Some(image) = image else {
            if journal.is_some() {
                return Err(Error::Corrupt);
            }
            self.state = State::Absent;
            return Ok(false);
        };
        if image.len() != HEADER_LEN + self.block_size || image[..HEADER_LEN] != header(&IMAGE_MAGIC, &self.key, self.block_size)[..] {
            return Err(Error::Corrupt);
        }
        block.copy_from_slice(&image[HEADER_LEN..]);
        // Applied whether or not the image already holds it: what reads back may not be on the
        // disk yet, so the next replacement writes and syncs it again before the journal goes.
        let redo = match journal {
            Some(journal) => parse_journal(&journal, &self.key, self.block_size)?,
            None => None,
        };
        for (range, bytes) in redo.iter().flatten() {
            block[range.clone()].copy_from_slice(bytes);
        }
        self.state = State::Present { redo };
        Ok(true)
    }

    fn replace(&mut self, next: &[u8]) -> Result<()> {
        self.replace_regions(next, &[0..self.block_size])
    }

    fn replace_regions(&mut self, next: &[u8], changed: &[Range<usize>]) -> Result<()> {
        validate_regions(self.block_size, next, changed)?;
        let result = match std::mem::replace(&mut self.state, State::Failed) {
            State::Unknown => {
                self.state = State::Unknown;
                return Err(Error::Storage);
            }
            State::Failed => return Err(Error::Storage),
            State::Absent => {
                let bytes = [&header(&IMAGE_MAGIC, &self.key, self.block_size)[..], next].concat();
                self.files.create(Part::Image, &bytes)
            }
            State::Present { redo } => self.commit(next, changed, redo),
        };
        if let Err(err) = result {
            tracing::error!("cannot write tenderlink's signing image; signing stops: {err}");
            return Err(Error::Storage);
        }
        self.state = State::Present { redo: None };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{Rng, RngExt, SeedableRng};
    use rand_chacha::ChaCha20Rng;

    const KEY: [u8; 32] = [1; 32];

    /// One file as a disk holds it: what reads see, and what survives a crash. Writes not yet
    /// synced may each land whole, in part (any of their 16-byte pieces), or not at all.
    #[derive(Clone, Default)]
    struct SimFile {
        current: Option<Vec<u8>>,
        durable: Option<Vec<u8>>,
        pending: Vec<SimOp>,
    }

    #[derive(Clone)]
    enum SimOp {
        Create,
        Write(u64, Vec<u8>),
        SetLen(u64),
    }

    fn apply(file: &mut Option<Vec<u8>>, op: &SimOp) {
        match op {
            SimOp::Create => {
                file.get_or_insert_with(Vec::new);
            }
            SimOp::Write(at, bytes) => {
                let Some(file) = file.as_mut() else { return };
                let at = *at as usize;
                if file.len() < at + bytes.len() {
                    file.resize(at + bytes.len(), 0);
                }
                file[at..at + bytes.len()].copy_from_slice(bytes);
            }
            SimOp::SetLen(len) => {
                if let Some(file) = file.as_mut() {
                    file.resize(*len as usize, 0);
                }
            }
        }
    }

    /// Both files, failing every operation from the `fail_at`th on, as a disk does once power is
    /// lost; `ops` counts them.
    #[derive(Clone, Default)]
    struct SimFiles {
        files: [SimFile; 2],
        ops: u64,
        fail_at: Option<u64>,
    }

    impl SimFiles {
        fn step(&mut self) -> io::Result<()> {
            self.ops += 1;
            if self.fail_at.is_some_and(|at| self.ops >= at) {
                return Err(io::Error::other("the simulated disk lost power"));
            }
            Ok(())
        }

        /// The files as a restart finds them after a crash now.
        fn crashed(&self, rng: &mut ChaCha20Rng) -> SimFiles {
            let mut after = SimFiles::default();
            for (file, out) in self.files.iter().zip(&mut after.files) {
                let mut bytes = file.durable.clone();
                for op in &file.pending {
                    match (op, rng.random_range(0..3)) {
                        (_, 0) => {}
                        (SimOp::Write(at, data), 1) => {
                            for (i, piece) in data.chunks(16).enumerate() {
                                if rng.random_bool(0.5) {
                                    apply(&mut bytes, &SimOp::Write(at + 16 * i as u64, piece.to_vec()));
                                }
                            }
                        }
                        (op, _) => apply(&mut bytes, op),
                    }
                }
                *out = SimFile { current: bytes.clone(), durable: bytes, pending: Vec::new() };
            }
            after
        }
    }

    impl Files for SimFiles {
        fn read(&mut self, part: Part) -> io::Result<Option<Vec<u8>>> {
            self.step()?;
            Ok(self.files[part as usize].current.clone())
        }

        fn write_at(&mut self, part: Part, at: u64, bytes: &[u8]) -> io::Result<()> {
            self.step()?;
            let file = &mut self.files[part as usize];
            if file.current.is_none() {
                apply(&mut file.current, &SimOp::Create);
                file.pending.push(SimOp::Create);
            }
            let op = SimOp::Write(at, bytes.to_vec());
            apply(&mut file.current, &op);
            file.pending.push(op);
            Ok(())
        }

        fn set_len(&mut self, part: Part, len: u64) -> io::Result<()> {
            self.step()?;
            let file = &mut self.files[part as usize];
            apply(&mut file.current, &SimOp::SetLen(len));
            file.pending.push(SimOp::SetLen(len));
            Ok(())
        }

        fn sync(&mut self, part: Part) -> io::Result<()> {
            self.step()?;
            let file = &mut self.files[part as usize];
            file.durable = file.current.clone();
            file.pending.clear();
            Ok(())
        }

        fn create(&mut self, part: Part, bytes: &[u8]) -> io::Result<()> {
            self.step()?;
            self.files[part as usize] = SimFile { current: Some(bytes.to_vec()), durable: Some(bytes.to_vec()), pending: Vec::new() };
            Ok(())
        }
    }

    fn loaded<F: Files>(store: &mut SigningImageStore<F>) -> Result<Option<Vec<u8>>> {
        let mut block = vec![0; store.block_size];
        Ok(store.load(&mut block)?.then_some(block))
    }

    /// Ordered, disjoint, nonempty ranges of `size`, some adjacent; sometimes the whole image.
    fn random_ranges(rng: &mut ChaCha20Rng, size: usize) -> Vec<Range<usize>> {
        if rng.random_range(0..8) == 0 {
            return vec![0..size];
        }
        let mut ranges = Vec::new();
        let mut at = 0;
        while at < size && ranges.len() < 6 {
            let start = if rng.random_bool(0.3) { at } else { rng.random_range(at..size) };
            let max_len = rng.random_range(1..=size);
            let end = rng.random_range(start + 1..=size.min(start + max_len));
            ranges.push(start..end);
            at = end;
            if rng.random_bool(0.4) {
                break;
            }
        }
        ranges
    }

    /// After an interrupted replacement, the store loads the whole old image or the whole new
    /// one. Once replacement reports success, only the new image is permitted after a crash.
    /// Replacements change random ranges, sometimes all of the image. Crashes cut
    /// the journal, the image writes, and the writes that finish a journal a crash left behind.
    #[test]
    fn a_crash_anywhere_leaves_the_old_image_or_the_new_one() {
        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| rand::rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let cases: u64 = std::env::var("CROSSLINK_FUZZ_CASES").ok().and_then(|s| s.parse().ok()).unwrap_or(64);
        // P-066 observes the simulated store's inputs and outputs. Only random test data is traced.
        let mut trace = std::env::var_os("CHECKPOINT_TRACE").map(|path| {
            let mut file = io::BufWriter::new(File::create_new(path).unwrap());
            writeln!(file, "Checkpoint 1 {seed} {cases}").unwrap();
            file
        });

        let (mut confirmed, mut came_back_new, mut came_back_old, mut redone) = (0, 0, 0, 0);
        for case in 0..cases {
            let mut rng = ChaCha20Rng::seed_from_u64(seed ^ case.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let size = rng.random_range(1..600);
            let mut store = SigningImageStore::new(SimFiles::default(), KEY, size);
            let mut committed: Option<Vec<u8>> = loaded(&mut store).unwrap();
            assert_eq!(committed, None);
            for step in 0..rng.random_range(1..80) {
                let context = format!("seed {seed} case {case} step {step}");
                let old = committed.clone();
                let mut next = old.clone().unwrap_or_else(|| vec![0; size]);
                let changed = random_ranges(&mut rng, size);
                for range in &changed {
                    rng.fill_bytes(&mut next[range.clone()]);
                }
                let crash_now = rng.random_range(0..3) == 0;
                if crash_now {
                    store.files.fail_at = Some(store.files.ops + rng.random_range(1..12));
                }
                let result = store.replace_regions(&next, &changed);
                match &result {
                    Ok(()) => committed = Some(next.clone()),
                    Err(err) => assert!(crash_now, "{context}: {err:?} without a crash"),
                }
                if crash_now {
                    let files = store.files.crashed(&mut rng);
                    store = SigningImageStore::new(files, KEY, size);
                    let back = loaded(&mut store).unwrap_or_else(|err| panic!("{context}: {err:?} after a crash"));
                    if let Some(file) = &mut trace {
                        let image = |bytes: Option<&[u8]>| bytes.map_or_else(|| "-".to_owned(), hex::encode);
                        writeln!(
                            file,
                            "{case} {step} {} {} {} {}",
                            result.is_ok(),
                            image(old.as_deref()),
                            hex::encode(&next),
                            image(back.as_deref()),
                        )
                        .unwrap();
                    }
                    if result.is_ok() {
                        assert_eq!(back.as_ref(), Some(&next), "{context}: acknowledged replacement lost after a crash");
                        confirmed += 1;
                    } else if back.as_ref() == Some(&next) {
                        came_back_new += 1;
                    } else {
                        assert_eq!(back, old, "{context}: neither the old image nor the new one");
                        came_back_old += 1;
                    }
                    let image_file = store.files.files[Part::Image as usize].current.as_ref().map(|file| file[HEADER_LEN..].to_vec());
                    if back.is_some() && image_file != back {
                        redone += 1;
                    }
                    committed = back;
                } else if rng.random_range(0..10) == 0 {
                    let files = store.files.clone();
                    store = SigningImageStore::new(files, KEY, size);
                    assert_eq!(loaded(&mut store).unwrap(), committed, "{context}: reopened");
                }
            }
            store.files.fail_at = None;
            assert_eq!(loaded(&mut store).unwrap(), committed, "seed {seed} case {case}: at the end");
        }
        let crashes = confirmed + came_back_new + came_back_old;
        if let Some(mut file) = trace {
            writeln!(file, "End {crashes} {confirmed} {came_back_new} {came_back_old} {redone}").unwrap();
            file.flush().unwrap();
        }
        eprintln!("{crashes} crashes: {confirmed} confirmed, {came_back_new} new and {came_back_old} old after errors, {redone} journals applied again");
        if cases >= 16 {
            assert!(confirmed > 0 && came_back_new > 0 && came_back_old > 0 && redone > 0, "seed {seed}: the crashes missed a path");
        }
    }

    /// A replacement writes the journal and the changed ranges, not the image's untouched bytes.
    #[test]
    fn a_replacement_writes_only_what_changed() {
        let size = 10_000;
        let mut store = SigningImageStore::new(SimFiles::default(), KEY, size);
        assert_eq!(loaded(&mut store).unwrap(), None);
        let mut image = vec![7; size];
        store.replace_regions(&image, &[0..10]).unwrap();
        assert_eq!(loaded(&mut store).unwrap(), Some(image.clone()), "the first replacement writes all of it");
        image[100..120].fill(9);
        store.files.files[Part::Image as usize].pending.clear();
        let before = store.files.files.clone();
        store.replace_regions(&image, &[100..120]).unwrap();
        let journal = store.files.files[Part::Journal as usize].durable.as_ref().unwrap();
        assert!(journal.len() < 200, "the journal holds 20 bytes and their range");
        let image_file = store.files.files[Part::Image as usize].durable.as_ref().unwrap();
        let old_file = before[Part::Image as usize].durable.as_ref().unwrap();
        let differ: Vec<usize> = (0..image_file.len()).filter(|&i| image_file[i] != old_file[i]).collect();
        assert_eq!(differ, (HEADER_LEN + 100..HEADER_LEN + 120).collect::<Vec<_>>());
    }

    #[test]
    fn the_image_names_its_key_and_size_and_refuses_damage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(IMAGE_FILE_NAME);
        let open = |key, size| SigningImageStore::new(DiskFiles::new(&path), key, size);
        assert!(!exists(&path));
        let mut store = open(KEY, 64);
        assert_eq!(loaded(&mut store).unwrap(), None);
        assert_eq!(store.load(&mut [0; 63]), Err(Error::Storage));
        assert_eq!(store.replace(&[3; 65]), Err(Error::Storage));
        assert!(!exists(&path), "a refused replacement writes nothing");
        assert_eq!(store.replace_regions(&[3; 64], &[]), Err(Error::Storage));
        assert_eq!(loaded(&mut store).unwrap(), None);
        store.replace_regions(&[3; 64], &[5..6]).unwrap();
        assert!(exists(&path));
        let mut image = [3; 64];
        image[20..30].fill(4);
        store.replace_regions(&image, &[20..30]).unwrap();
        drop(store);
        assert_eq!(loaded(&mut open(KEY, 64)).unwrap(), Some(image.to_vec()));
        assert_eq!(loaded(&mut open([2; 32], 64)), Err(Error::Corrupt), "another key's image");
        assert_eq!(loaded(&mut open(KEY, 65)), Err(Error::Corrupt), "another size's image");

        let journal_path = path.with_file_name(JOURNAL_FILE_NAME);
        let journal_bytes = std::fs::read(&journal_path).unwrap();
        std::fs::write(&journal_path, &journal_bytes[..journal_bytes.len() - 1]).unwrap();
        assert_eq!(loaded(&mut open(KEY, 64)).unwrap(), Some(image.to_vec()), "a torn journal leaves the image");
        std::fs::write(&journal_path, journal(&[2; 32], &image, &[0..1])).unwrap();
        assert_eq!(loaded(&mut open(KEY, 64)), Err(Error::Corrupt), "another key's whole journal");
        let image_bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(exists(&path), "a journal alone is state");
        assert_eq!(loaded(&mut open(KEY, 64)), Err(Error::Corrupt), "a journal without its image");
        std::fs::remove_file(&journal_path).unwrap();
        std::fs::write(&path, &image_bytes[..image_bytes.len() - 1]).unwrap();
        assert_eq!(loaded(&mut open(KEY, 64)), Err(Error::Corrupt), "a short image");

        #[cfg(unix)]
        for file in [&path, &journal_path] {
            let other = dir.path().join("elsewhere");
            std::fs::remove_file(&path).ok();
            std::os::unix::fs::symlink(&other, file).unwrap();
            assert!(exists(&path), "a symlink to nowhere is state");
            std::fs::remove_file(file).unwrap();
            assert!(!exists(&path));
        }
    }

    /// Tenderlink's own store keeps its image in these files: what it flushed is there when it is opened
    /// again, nothing is written by opening or by dropping it, and a flipped byte is refused.
    #[test]
    fn durable_store_reopens_from_the_files() {
        use tenderlink::engine::{durable::{DurableStore, Limits}, Config, Member, Storage, Timeouts};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(IMAGE_FILE_NAME);
        let limits = Limits { max_members: 4, max_body: 128 };
        let config = Config::new(
            [42; 32],
            vec![Member::single_ed25519(ed25519_zebra::VerificationKeyBytes::from(&ed25519_zebra::SigningKey::from([1; 32])).into(), 1)],
            limits.max_body,
            10,
            Timeouts { propose: 30, prevote: 5, precommit: 10, inc_propose: 3, inc_prevote: 1, inc_precommit: 2 },
        )
        .unwrap();
        let open = || DurableStore::open_buffered(SigningImageFile::open(&path, KEY, limits).unwrap(), limits).unwrap();
        let mut store = open();
        store.seal_config(&config).unwrap();
        drop(store);
        assert!(!exists(&path), "an unflushed store writes nothing");
        let mut store = open();
        store.seal_config(&config).unwrap();
        for (slot, body) in [&b"alpha"[..], b"bravo", b"charlie"].into_iter().enumerate() {
            store.write_body(slot, body).unwrap();
        }
        store.flush().unwrap();
        store.write_body(2, b"not flushed").unwrap();
        drop(store);
        let files = || [std::fs::read(&path).unwrap(), std::fs::read(path.with_file_name(JOURNAL_FILE_NAME)).unwrap_or_default()];
        let written = files();
        let store = open();
        assert_eq!([store.body(0), store.body(1), store.body(2)], [&b"alpha"[..], b"bravo", b"charlie"]);
        drop(store);
        assert_eq!(files(), written, "opening and dropping write nothing");
        check_image_validation(&written[0], limits);
        let mut damaged = written[0].clone();
        damaged[HEADER_LEN + 9] ^= 1;
        std::fs::write(&path, &damaged).unwrap();
        assert!(matches!(DurableStore::open_buffered(SigningImageFile::open(&path, KEY, limits).unwrap(), limits), Err(Error::Corrupt)));
    }

    // P-067. Feed real files to both layers. The trace contains only the
    // fixture name and the observed result, never the key or image bytes.
    fn check_image_validation(image: &[u8], limits: tenderlink::engine::durable::Limits) {
        use tenderlink::engine::{durable::{image_regions, DurableStore}, Storage};
        use std::fmt::Write as _;
        let mut trace = String::from("ImageValidation 1\n");
        let mut check = |case, bytes: Option<&[u8]>, log: Option<&[u8]>, key, expected: &str| {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(IMAGE_FILE_NAME);
            if let Some(bytes) = bytes {
                fs::write(&path, bytes).unwrap();
            }
            if let Some(log) = log {
                fs::write(dir.path().join(JOURNAL_FILE_NAME), log).unwrap();
            }
            let file = SigningImageFile::open(&path, key, limits).unwrap();
            let result = match DurableStore::open_buffered(file, limits) {
                Err(Error::Corrupt) => "Reject",
                Err(err) => panic!("{case}: unexpected error {err:?}"),
                Ok(store) if store.body(0).is_empty() => "Empty",
                Ok(store) => {
                    assert_eq!([store.body(0), store.body(1), store.body(2)], [&b"alpha"[..], b"bravo", b"charlie"]);
                    "Load"
                }
            };
            writeln!(trace, "{case} {result}").unwrap();
            assert_eq!(result, expected, "{case}");
        };
        let other = [2; 32];
        let payload = &image[HEADER_LEN..];
        let redo = |key| journal(key, payload, &[0..payload.len()]);
        let full = redo(&KEY);
        let torn = &full[..full.len() - 1];
        check("Absent", None, None, KEY, "Empty");
        check("Intact", Some(image), None, KEY, "Load");
        check("WrongKey", Some(image), None, other, "Reject");
        check("Short", Some(&image[..image.len() - 1]), None, KEY, "Reject");
        check("Orphan", None, Some(&full), KEY, "Reject");
        check("ForeignJournal", Some(image), Some(&redo(&other)), KEY, "Reject");
        check("Torn", Some(image), Some(torn), KEY, "Load");
        let mut damaged = image.to_vec();
        damaged[0] ^= 1;
        check("BadHeader", Some(&damaged), Some(&full), KEY, "Reject");
        for (case, region) in ["Metadata", "Body0", "Body1", "Body2"].into_iter().zip(image_regions(limits).unwrap()) {
            let mut damaged = image.to_vec();
            damaged[HEADER_LEN + region.start + if region.start == 0 { 16 } else { 0 }] ^= 1;
            check(case, Some(&damaged), None, KEY, "Reject");
        }
        let mut damaged = image.to_vec();
        damaged[HEADER_LEN + 16] ^= 1;
        check("Unrepaired", Some(&damaged), Some(torn), KEY, "Reject");
        check("Repaired", Some(&damaged), Some(&full), KEY, "Load");
        if let Some(path) = std::env::var_os("IMAGE_VALIDATION_TRACE") {
            fs::write(path, trace).unwrap();
        }
    }

    #[test]
    fn the_image_sits_beside_the_seed() {
        assert_eq!(image_path_for_seed(Path::new("/a/b/secret.seed")), Path::new("/a/b/tenderlink.img"));
    }

    /// One node at a time signs from an image: a second is refused while the first holds its
    /// lock, and the lock alone is no signing state.
    #[test]
    fn a_second_node_is_refused_the_image_while_the_first_holds_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(IMAGE_FILE_NAME);
        let held = lock(&path).unwrap();
        assert!(lock(&path).is_err(), "a second node is refused while the first holds it");
        assert!(!exists(&path), "the lock is no signing state");
        drop(held);
        // A process another test spawns meanwhile shares this one's open files until it execs,
        // and with them the lock, for a moment.
        assert!((0..200).any(|_| lock(&path).is_ok() || { std::thread::sleep(std::time::Duration::from_millis(10)); false }), "the lock goes with its node");
    }
}
