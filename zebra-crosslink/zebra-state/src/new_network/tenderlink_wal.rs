//! Tenderlink's write-ahead log: for each recent BFT height, the record of what this node's
//! finalizer key signed there (`tenderlink::Wal::encode`), which it resumes from after a restart
//! instead of signing anything else.
//!
//! It is a file in the seed's directory, [`WAL_FILE_NAME`], not part of the chain state: deleting
//! or rebuilding the state, as a resync does, keeps it, and a node run on the same seed finds it.
//! The file names the finalizer key it records, and its node holds it locked, so one WAL serves
//! one key and one node at a time.
//!
//! The file is a header, then entries appended one per write, each synced before the write
//! returns: tenderlink sends what it signed only once it holds this. The newest entry for a
//! height is its record. Read back, the entries replay the pruning rule the state kept them under
//! ([`TENDERLINK_WAL_HEIGHTS_KEPT`]), and every so many writes the file is rewritten to what that
//! leaves.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use zcash_primitives::bft::BftHeight64;

/// The WAL's file, in the seed's directory.
pub const WAL_FILE_NAME: &str = "tenderlink.wal";

/// How many BFT heights below a record written keep theirs. Not only the height being decided
/// needs its record: `restore` resumes BFT below a stored decision whose snapshot this state lost,
/// and there the record is what keeps this node to the lock it held.
pub const TENDERLINK_WAL_HEIGHTS_KEPT: u64 = 64;

/// Pruning never drops the WAL's newest record: writing a record drops only those more than
/// [`TENDERLINK_WAL_HEIGHTS_KEPT`] heights below it, and tenderlink writes only at heights within
/// that many of its newest. Relied on for double-signing safety: tenderlink signs nothing up to the
/// highest record's height where it holds none, and a node with any record starts tenderlink
/// without holding it back while catching up.
pub(crate) const ASSUME_WAL_KEEPS_ITS_NEWEST_RECORD: () = ();

/// Where the WAL of the node whose seed is at `seed` lives.
pub fn wal_path_for_seed(seed: &Path) -> PathBuf {
    seed.with_file_name(WAL_FILE_NAME)
}

const MAGIC: [u8; 8] = *b"TLWAL\0\0\x01";
const ASIDE_MAGIC: [u8; 8] = *b"TLASIDE\x01";
/// An aside entry's record starts with the tag it was set aside under.
const TAG_LEN: usize = 32;
const HEADER_LEN: usize = MAGIC.len() + 32;
/// An entry's height and record length, before its record.
const ENTRY_HEAD_LEN: usize = 8 + 4;
const CHECKSUM_LEN: usize = 8;
/// Writes between rewrites of the file to what the pruning rule keeps.
const WRITES_PER_REWRITE: usize = 256;

fn checksum(head: &[u8], record: &[u8]) -> [u8; CHECKSUM_LEN] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(head);
    hasher.update(record);
    hasher.finalize().as_bytes()[..CHECKSUM_LEN].try_into().expect("8 of 32 bytes")
}

fn entry(height: BftHeight64, record: &[u8]) -> Vec<u8> {
    let len = u32::try_from(record.len()).expect("a WAL record is far below 4 GiB");
    let mut bytes = Vec::with_capacity(ENTRY_HEAD_LEN + record.len() + CHECKSUM_LEN);
    bytes.extend_from_slice(&height.0.to_le_bytes());
    bytes.extend_from_slice(&len.to_le_bytes());
    bytes.extend_from_slice(record);
    let sum = checksum(&bytes[..ENTRY_HEAD_LEN], record);
    bytes.extend_from_slice(&sum);
    bytes
}

fn header(key: &[u8; 32]) -> Vec<u8> {
    [&MAGIC[..], &key[..]].concat()
}

/// What a WAL file holds: its entries in order, and how many of its bytes they and the header
/// span. Bytes past that are a torn last append, which a crash left before it was synced.
struct Parsed {
    entries: Vec<(BftHeight64, Vec<u8>)>,
    valid_len: usize,
}

/// Reads the WAL file `bytes`, or with `ASIDE_MAGIC` the aside file, as belonging to `key`. An entry that does not read is a torn last
/// append only when it reaches the end of the file: each append is synced before the next starts,
/// so a crash can tear the last alone. One that fails with bytes after it means the file was
/// damaged, and nothing in it can be trusted to say what the key signed.
fn parse(bytes: &[u8], magic: &[u8; 8], key: &[u8; 32]) -> io::Result<Parsed> {
    if bytes.len() < HEADER_LEN || bytes[..MAGIC.len()] != magic[..] {
        return Err(io::Error::other("not a tenderlink WAL file"));
    }
    if bytes[MAGIC.len()..HEADER_LEN] != key[..] {
        return Err(io::Error::other("this tenderlink WAL belongs to another finalizer key"));
    }
    let mut entries = Vec::new();
    let mut at = HEADER_LEN;
    while at < bytes.len() {
        let rest = &bytes[at..];
        let fits = |len: usize| rest.len() >= len;
        if !fits(ENTRY_HEAD_LEN) {
            break;
        }
        let height = BftHeight64(u64::from_le_bytes(rest[..8].try_into().expect("8 bytes")));
        let len = u32::from_le_bytes(rest[8..ENTRY_HEAD_LEN].try_into().expect("4 bytes")) as usize; // u32 fits usize
        let end = ENTRY_HEAD_LEN + len + CHECKSUM_LEN;
        if !fits(end) {
            break;
        }
        let record = &rest[ENTRY_HEAD_LEN..ENTRY_HEAD_LEN + len];
        if rest[ENTRY_HEAD_LEN + len..end] != checksum(&rest[..ENTRY_HEAD_LEN], record) {
            if rest.len() == end {
                break;
            }
            return Err(io::Error::other(format!("the tenderlink WAL is damaged at byte {at}")));
        }
        entries.push((height, record.to_vec()));
        at += end;
    }
    Ok(Parsed { entries, valid_len: at })
}

/// The records `entries` leave, by height: each replaces its height's and drops those more than
/// [`TENDERLINK_WAL_HEIGHTS_KEPT`] below it, as the state kept them.
fn replay(entries: Vec<(BftHeight64, Vec<u8>)>) -> BTreeMap<u64, Vec<u8>> {
    let mut records = BTreeMap::new();
    for (height, record) in entries {
        let keep_from = height.0.saturating_sub(TENDERLINK_WAL_HEIGHTS_KEPT);
        records.retain(|&kept, _| kept >= keep_from);
        records.insert(height.0, record);
    }
    records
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

fn open_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    // Lets the rewrite rename a new file over this one while it is open.
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 7);
    options
}

/// This node's tenderlink WAL, open and locked.
pub struct TenderlinkWal {
    path: PathBuf,
    key: [u8; 32],
    /// The locked file, and the writes since it was last rewritten. All reads go through it: a
    /// Windows lock refuses reads through any other handle.
    file: Mutex<(File, usize)>,
}

impl TenderlinkWal {
    /// Opens the WAL at `path` for finalizer `key`, creating an empty one if there is none, and
    /// cuts off a torn last append. Refuses one that another node holds open, one that belongs to
    /// another key, and one that is damaged.
    pub fn open(path: &Path, key: [u8; 32]) -> io::Result<TenderlinkWal> {
        let file = match open_options().create_new(true).open(path) {
            Ok(mut file) => {
                file.try_lock().map_err(|_| io::Error::other("another node holds this tenderlink WAL open"))?;
                file.write_all(&header(&key))?;
                file.sync_all()?;
                sync_directory(path)?;
                file
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                let file = open_options().open(path)?;
                file.try_lock().map_err(|_| io::Error::other("another node holds this tenderlink WAL open"))?;
                file
            }
            Err(err) => return Err(err),
        };
        let wal = TenderlinkWal { path: path.to_path_buf(), key, file: Mutex::new((file, 0)) };
        {
            let mut guard = wal.file.lock().unwrap();
            let file = &mut guard.0;
            let bytes = read_all(file)?;
            if bytes.len() < HEADER_LEN {
                // A crash while creating it, before its header was synced: no entry was ever written.
                file.set_len(0)?;
                file.seek(SeekFrom::Start(0))?;
                file.write_all(&header(&key))?;
                file.sync_all()?;
            } else {
                let parsed = parse(&bytes, &MAGIC, &key)?;
                if parsed.valid_len < bytes.len() {
                    tracing::warn!(
                        "the tenderlink WAL at {} ends in {} bytes of a write a crash cut short; dropping them",
                        path.display(),
                        bytes.len() - parsed.valid_len,
                    );
                    file.set_len(parsed.valid_len as u64)?; // usize fits u64
                    file.sync_all()?;
                }
            }
        }
        Ok(wal)
    }

    /// Every record, ascending by height.
    pub fn records(&self) -> io::Result<Vec<(BftHeight64, Vec<u8>)>> {
        let mut guard = self.file.lock().unwrap();
        let bytes = read_all(&mut guard.0)?;
        let parsed = parse(&bytes, &MAGIC, &self.key)?;
        Ok(replay(parsed.entries).into_iter().map(|(height, record)| (BftHeight64(height), record)).collect())
    }

    /// Stores the record for `height`, replacing the one stored before, and drops those more than
    /// [`TENDERLINK_WAL_HEIGHTS_KEPT`] heights below it. Synced to disk before it returns.
    pub fn write(&self, height: BftHeight64, record: &[u8]) -> io::Result<()> {
        let () = ASSUME_WAL_KEEPS_ITS_NEWEST_RECORD;
        let mut guard = self.file.lock().unwrap();
        let (file, writes) = &mut *guard;
        let end = file.seek(SeekFrom::End(0))?;
        if let Err(err) = file.write_all(&entry(height, record)).and_then(|()| file.sync_all()) {
            // An append that failed part way would leave the next one behind bytes that do not
            // read, and the file damaged: take it back off.
            let _ = file.set_len(end).and_then(|()| file.sync_all());
            return Err(err);
        }
        *writes += 1;
        if *writes >= WRITES_PER_REWRITE {
            self.rewrite(file)?;
            *writes = 0;
        }
        Ok(())
    }

    /// Replaces the file with one holding only the records its entries leave. The new file is
    /// complete and synced before it is renamed over the old, so a crash leaves one or the other,
    /// and both hold every record.
    fn rewrite(&self, file: &mut File) -> io::Result<()> {
        let bytes = read_all(file)?;
        let records = replay(parse(&bytes, &MAGIC, &self.key)?.entries);
        self.rewrite_as(file, &records)
    }

    /// Replaces the file with one holding `records`, complete and synced before it is renamed
    /// over the old, so a crash leaves one or the other.
    fn rewrite_as(&self, file: &mut File, records: &BTreeMap<u64, Vec<u8>>) -> io::Result<()> {
        let mut fresh = header(&self.key);
        for (height, record) in records {
            fresh.extend_from_slice(&entry(BftHeight64(*height), record));
        }
        let temp_path = self.path.with_extension("wal.new");
        let mut temp = open_options().create(true).truncate(true).open(&temp_path)?;
        temp.try_lock().map_err(|_| io::Error::other("another node holds this tenderlink WAL's rewrite open"))?;
        temp.write_all(&fresh)?;
        temp.sync_all()?;
        std::fs::rename(&temp_path, &self.path)?;
        sync_directory(&self.path)?;
        *file = temp;
        Ok(())
    }

    /// Takes in records kept somewhere else for this key: those the state kept before the WAL
    /// moved here. A height this WAL holds nothing for takes the record as it is. A height whose
    /// two records differ gets an empty one, which reads as no record: this node cannot know which
    /// it signed last, so it signs nothing there. Returns the heights in conflict.
    pub fn take_in(&self, records: &[(BftHeight64, Vec<u8>)]) -> io::Result<Vec<BftHeight64>> {
        let held: BTreeMap<u64, Vec<u8>> = self.records()?.into_iter().map(|(height, record)| (height.0, record)).collect();
        let mut conflicts = Vec::new();
        for (height, record) in records {
            match held.get(&height.0) {
                None => self.write(*height, record)?,
                Some(kept) if kept == record => {}
                Some(_) => {
                    self.write(*height, &[])?;
                    conflicts.push(*height);
                }
            }
        }
        Ok(conflicts)
    }

    fn aside_path(&self) -> PathBuf {
        self.path.with_extension("aside")
    }

    /// Takes the records at `from` and every height above it out of the WAL, and keeps each in
    /// the aside file beside it under `tag(height)`. The key then signs at those heights as one
    /// that never signed there, so this is only for records signed under a vote namespace that no
    /// longer holds at their heights. `tag` names that namespace, and `set_aside` gives the
    /// records back for the day it holds again. Every height from `from` up goes, since a record
    /// left above would keep the key from signing at `from`: tenderlink signs nothing below its
    /// highest record where it holds none.
    ///
    /// `withhold_at_from` leaves an empty record at `from` in their place, which has the key sign
    /// nothing there: for a record that also holds votes signed under the namespace that holds
    /// now, which no new vote at that height may contradict.
    ///
    /// Each record is in the aside file, synced, before the WAL loses any, and the WAL loses them
    /// all at once, so a call a crash cut short is finished by making it again. Returns the
    /// heights taken out.
    pub fn set_aside_from(&self, from: BftHeight64, withhold_at_from: bool, tag: impl Fn(BftHeight64) -> [u8; TAG_LEN]) -> io::Result<Vec<BftHeight64>> {
        let mut guard = self.file.lock().unwrap();
        let (file, writes) = &mut *guard;
        let mut records = replay(parse(&read_all(file)?, &MAGIC, &self.key)?.entries);
        let taken = records.split_off(&from.0);
        if taken.is_empty() {
            return Ok(Vec::new());
        }
        if withhold_at_from {
            records.insert(from.0, Vec::new());
        }
        let aside_path = self.aside_path();
        let mut aside = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&aside_path)?;
        let held = read_all(&mut aside)?;
        // Shorter than a header is a crash while creating it, as for the WAL.
        let (held_len, held_entries) = if held.len() < HEADER_LEN {
            (0, Vec::new())
        } else {
            let parsed = parse(&held, &ASIDE_MAGIC, &self.key)?;
            (parsed.valid_len, parsed.entries)
        };
        let mut append = if held_len == 0 { [&ASIDE_MAGIC[..], &self.key[..]].concat() } else { Vec::new() };
        for (height, record) in &taken {
            let tagged = [&tag(BftHeight64(*height))[..], &record[..]].concat();
            // Already there when a crash came between this append and the rewrite below.
            if !held_entries.iter().any(|(held_height, held)| held_height.0 == *height && *held == tagged) {
                append.extend_from_slice(&entry(BftHeight64(*height), &tagged));
            }
        }
        aside.set_len(held_len as u64)?; // usize fits u64
        aside.seek(SeekFrom::End(0))?;
        aside.write_all(&append)?;
        aside.sync_all()?;
        sync_directory(&aside_path)?;
        self.rewrite_as(file, &records)?;
        *writes = 0;
        Ok(taken.into_keys().map(BftHeight64).collect())
    }

    /// Every record `set_aside_from` took out of this WAL, oldest first: the tag it was set aside
    /// under, its height, and the record. Nothing ever leaves the aside file.
    pub fn set_aside(&self) -> io::Result<Vec<([u8; TAG_LEN], BftHeight64, Vec<u8>)>> {
        let bytes = match std::fs::read(self.aside_path()) {
            Ok(bytes) if bytes.len() >= HEADER_LEN => bytes,
            Ok(_) => return Ok(Vec::new()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err),
        };
        parse(&bytes, &ASIDE_MAGIC, &self.key)?
            .entries
            .into_iter()
            .map(|(height, tagged)| {
                let (tag, record) = tagged
                    .split_at_checked(TAG_LEN)
                    .ok_or_else(|| io::Error::other("the tenderlink aside file holds an entry without a tag"))?;
                Ok((tag.try_into().expect("TAG_LEN bytes"), height, record.to_vec()))
            })
            .collect()
    }
}

/// The finalizer key the WAL file at `path` belongs to, from its header: for tests that handle a
/// node's WAL from outside it.
#[cfg(any(test, feature = "proptest-impl"))]
pub fn key_of(path: &Path) -> io::Result<[u8; 32]> {
    let bytes = std::fs::read(path)?;
    if bytes.len() < HEADER_LEN || bytes[..MAGIC.len()] != MAGIC {
        return Err(io::Error::other("not a tenderlink WAL file"));
    }
    Ok(bytes[MAGIC.len()..HEADER_LEN].try_into().expect("32 bytes"))
}

fn read_all(file: &mut File) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(0))?;
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 32] = [7; 32];

    fn records(wal: &TenderlinkWal) -> Vec<(u64, Vec<u8>)> {
        wal.records().unwrap().into_iter().map(|(height, record)| (height.0, record)).collect()
    }

    #[test]
    fn records_survive_reopening_and_drop_only_far_below_the_one_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(WAL_FILE_NAME);
        {
            let wal = TenderlinkWal::open(&path, KEY).unwrap();
            wal.write(BftHeight64(3), b"three").unwrap();
            wal.write(BftHeight64(3 + TENDERLINK_WAL_HEIGHTS_KEPT), b"kept").unwrap();
            wal.write(BftHeight64(5), b"five").unwrap();
            wal.write(BftHeight64(4 + TENDERLINK_WAL_HEIGHTS_KEPT), b"newest").unwrap();
        }
        let wal = TenderlinkWal::open(&path, KEY).unwrap();
        // Writing 4 + KEPT dropped 3, below 4; 5 is within KEPT of it.
        assert_eq!(records(&wal), vec![
            (5, b"five".to_vec()),
            (3 + TENDERLINK_WAL_HEIGHTS_KEPT, b"kept".to_vec()),
            (4 + TENDERLINK_WAL_HEIGHTS_KEPT, b"newest".to_vec()),
        ]);
    }

    #[test]
    fn one_node_one_key_holds_a_wal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(WAL_FILE_NAME);
        let wal = TenderlinkWal::open(&path, KEY).unwrap();
        assert!(TenderlinkWal::open(&path, KEY).is_err(), "a second node is refused while the first holds it");
        drop(wal);
        assert!(TenderlinkWal::open(&path, [8; 32]).is_err(), "another key is refused");
        assert!(TenderlinkWal::open(&path, KEY).is_ok());
    }

    /// A crash part way through an append leaves a torn last entry, which opening cuts off: its
    /// write never returned, so nothing it held was sent. A damaged entry with more after it is no
    /// torn append, and the WAL is refused.
    #[test]
    fn a_torn_last_append_is_cut_off_and_damage_before_the_end_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(WAL_FILE_NAME);
        {
            let wal = TenderlinkWal::open(&path, KEY).unwrap();
            wal.write(BftHeight64(1), b"one").unwrap();
            wal.write(BftHeight64(2), b"two").unwrap();
        }
        let whole = std::fs::read(&path).unwrap();
        let second = HEADER_LEN + entry(BftHeight64(1), b"one").len();
        for cut in second + 1..whole.len() {
            std::fs::write(&path, &whole[..cut]).unwrap();
            let wal = TenderlinkWal::open(&path, KEY).unwrap();
            assert_eq!(records(&wal), vec![(1, b"one".to_vec())], "cut at {cut}");
            drop(wal);
            assert_eq!(std::fs::read(&path).unwrap().len(), second, "the torn bytes are gone");
        }
        let mut flipped = whole.clone();
        flipped[whole.len() - 1] ^= 1;
        std::fs::write(&path, &flipped).unwrap();
        assert_eq!(records(&TenderlinkWal::open(&path, KEY).unwrap()), vec![(1, b"one".to_vec())], "a bad checksum at the end is torn");
        let mut damaged = whole.clone();
        damaged[HEADER_LEN + ENTRY_HEAD_LEN] ^= 1;
        std::fs::write(&path, &damaged).unwrap();
        assert!(TenderlinkWal::open(&path, KEY).is_err(), "damage with an entry after it is refused");
    }

    #[test]
    fn taking_in_records_keeps_both_and_blanks_a_height_they_disagree_on() {
        let dir = tempfile::tempdir().unwrap();
        let wal = TenderlinkWal::open(&dir.path().join(WAL_FILE_NAME), KEY).unwrap();
        wal.write(BftHeight64(7), b"held").unwrap();
        wal.write(BftHeight64(8), b"same").unwrap();
        let carried = vec![
            (BftHeight64(6), b"carried".to_vec()),
            (BftHeight64(7), b"other".to_vec()),
            (BftHeight64(8), b"same".to_vec()),
        ];
        assert_eq!(wal.take_in(&carried).unwrap(), vec![BftHeight64(7)]);
        assert_eq!(records(&wal), vec![(6, b"carried".to_vec()), (7, Vec::new()), (8, b"same".to_vec())]);
        // Taking the same records in again leaves the conflict blank.
        assert_eq!(wal.take_in(&carried).unwrap(), vec![BftHeight64(7)]);
        assert_eq!(records(&wal)[1], (7, Vec::new()));
    }

    /// Records read back as last written, and one is dropped only once a record is written more
    /// than `TENDERLINK_WAL_HEIGHTS_KEPT` heights above it, across the rewrites the writes bring
    /// on and across reopening. Heights mostly climb, by one or by a jump as after catching up;
    /// some are written again, some lower, as after a restart that resumes below a stored
    /// decision, and some lie at the ends of the range.
    #[test]
    fn records_read_back_and_drop_only_far_below_the_one_written() {
        use rand::{Rng, RngCore, SeedableRng};
        use rand_chacha::ChaCha20Rng;

        let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| rand::thread_rng().next_u64());
        eprintln!("CROSSLINK_FUZZ_SEED={seed}");
        let cases: u64 = std::env::var("CROSSLINK_FUZZ_CASES").ok().and_then(|s| s.parse().ok()).unwrap_or(8);

        let (mut total_dropped, mut total_lowered, mut total_rewrites) = (0, 0, 0);
        for case in 0..cases {
            let mut rng = ChaCha20Rng::seed_from_u64(seed ^ case.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(WAL_FILE_NAME);
            let mut wal = TenderlinkWal::open(&path, KEY).unwrap();

            let mut model: BTreeMap<u64, Vec<u8>> = BTreeMap::new();
            let mut height: u64 = match rng.gen_range(0..3) {
                0 => rng.gen_range(0..TENDERLINK_WAL_HEIGHTS_KEPT * 2),
                1 => u64::MAX - rng.gen_range(0..TENDERLINK_WAL_HEIGHTS_KEPT * 4),
                _ => rng.gen_range(0..u64::from(u32::MAX)),
            };
            let (mut dropped, mut lowered) = (0, 0);
            let steps = rng.gen_range(50..700);
            for step in 0..steps {
                height = match rng.gen_range(0..10) {
                    0..=4 => height.saturating_add(1),
                    5 => height,
                    6 | 7 => height.saturating_add(rng.gen_range(2..3 * TENDERLINK_WAL_HEIGHTS_KEPT)),
                    _ => { lowered += 1; height.saturating_sub(rng.gen_range(1..TENDERLINK_WAL_HEIGHTS_KEPT)) }
                };
                let mut record = vec![0u8; rng.gen_range(0..2048)];
                rng.fill_bytes(&mut record);
                wal.write(BftHeight64(height), &record).unwrap();

                let keep_from = height.saturating_sub(TENDERLINK_WAL_HEIGHTS_KEPT);
                let before = model.len();
                model.retain(|&h, _| h >= keep_from);
                dropped += before - model.len();
                model.insert(height, record);

                if rng.gen_range(0..50) == 0 {
                    drop(wal);
                    wal = TenderlinkWal::open(&path, KEY).unwrap();
                }
                let expected: Vec<(u64, Vec<u8>)> = model.iter().map(|(&h, r)| (h, r.clone())).collect();
                assert_eq!(records(&wal), expected, "seed {seed} case {case} step {step}: height {height}");
            }
            eprintln!("case {case}: {} records kept, {dropped} dropped, {lowered} writes lower than the last", model.len());
            total_dropped += dropped;
            total_lowered += lowered;
            total_rewrites += steps / WRITES_PER_REWRITE;
        }
        if cases >= 4 {
            assert!(total_dropped > 0 && total_lowered > 0 && total_rewrites > 0,
                "seed {seed}: {total_dropped} records dropped, {total_lowered} writes lower than the last, {total_rewrites} rewrites");
        }
    }

    #[test]
    fn the_wal_sits_in_the_seeds_directory() {
        assert_eq!(wal_path_for_seed(Path::new("/a/b/secret.seed")), Path::new("/a/b/tenderlink.wal"));
    }
}
