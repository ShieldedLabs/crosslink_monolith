//! Local evidence of equivocation: two votes one identity signed at one height, round and step
//! that sign different messages (pq-plan, "Optimistic refusal with co-signing").
//!
//! A node keeps what it sees in memory, appends each bundle to a log file as it is recorded when
//! its host names one, and its host exports the bundles on request. Nothing here goes on chain or
//! to peers, and nothing here decides whether a vote counts: the bundle only shows who signed
//! what, and which vote carried a co-signature by the identity's newest hot key.
//!
//! Duplicates and conflicts are judged by identity and signed message, never by signature bytes:
//! a finalizer may sign with fresh randomness, so the same vote signed twice can be two byte
//! strings for one message, and that is no equivocation.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use super::{BftHeight64, Config, Id, Member, PublicKey, Vote, VoteKind, vote_message};

/// The heights whose first votes are kept, counting down from the newest seen. Only votes at the
/// engine's own height are checked (and so seen here), so the newest two cover a height and the
/// one before it while the engine moves on.
const HEIGHTS_KEPT: u64 = 2;

/// The most first votes kept for one identity at one height, across rounds and steps: an honest
/// member signs two a round, so this covers several rounds. A member can sign valid votes for
/// many rounds (only `check_round` bounds them), each up to two signatures long (about 13 KB with
/// BLINCS signatures), so without this a flood would hold hundreds of MB; past it, that member's
/// further rounds at the height are not noted.
const FIRST_VOTES_PER_IDENTITY: usize = 8;

/// The most first votes kept, whatever their heights (100 members, two heights and
/// `FIRST_VOTES_PER_IDENTITY` stay below it). Above it the lowest are dropped first.
const FIRST_VOTES_KEPT: usize = 2048;

/// The bundles kept in memory for one identity: its newest. One proves it equivocated; every
/// bundle recorded is in the log, if the host names one.
const BUNDLES_PER_IDENTITY: usize = 4;

/// How far below the newest height seen a bundle is kept in memory: a day of BFT heights, one per
/// 25 s. Older bundles are in the log only.
const BUNDLE_HEIGHTS_KEPT: u64 = 3456;

/// The most bundles kept in memory, whatever their identities; above it the lowest heights go
/// first.
const BUNDLES_KEPT: usize = 256;

/// One vote of a bundle, with what its signatures cover, so it can be checked without tenderlink.
#[derive(Clone, Debug)]
pub struct SignedVote {
    /// The vote as it arrived, with its co-signature if one verified under the identity's newest
    /// published hot key (others are dropped on arrival).
    pub vote: Vote,
    /// The bytes the signature and the co-signature sign.
    pub message: Vec<u8>,
    pub context: &'static [u8],
    pub cosign_context: &'static [u8],
}

/// Two votes by one identity at one height, round and step, signing different messages.
#[derive(Clone, Debug)]
pub struct Bundle {
    pub identity: Id,
    pub height: BftHeight64,
    pub round: u64,
    pub kind: VoteKind,
    /// The hot key the height's roster names for the identity, which signed both votes, and its
    /// version. A co-signature's key is the version it names.
    pub key_version: u64,
    pub hot_key: PublicKey,
    /// The vote seen first, then the one that conflicts with it.
    pub votes: [SignedVote; 2],
}

impl Bundle {
    /// The bundle as one line of JSON: the identity, where it equivocated, the roster's key that
    /// signed both votes, and each vote with the exact bytes and contexts its signatures cover,
    /// in hex. What the evidence log holds, and what an export adds certificates to.
    pub fn to_json(&self) -> String {
        let step = match self.kind {
            VoteKind::Prevote => "prevote",
            VoteKind::Precommit => "precommit",
            VoteKind::Enter => "enter",
        };
        let votes: Vec<String> = self.votes.iter().map(SignedVote::to_json).collect();
        format!(
            r#"{{"identity":"{}","height":{},"round":{},"step":"{step}","hot_key":{{"version":{},"key":"{}"}},"votes":[{}]}}"#,
            hex::encode(self.identity),
            self.height,
            self.round,
            self.key_version,
            hex::encode(self.hot_key.to_bytes()),
            votes.join(","),
        )
    }
}

impl SignedVote {
    fn to_json(&self) -> String {
        let value = self.vote.content.id.map_or("null".to_string(), |id| format!(r#""{}""#, hex::encode(id)));
        let cosignature = self.vote.cosig.as_ref().map_or("null".to_string(), |cosig| {
            format!(
                r#"{{"version":{},"context":"{}","signature":"{}"}}"#,
                cosig.key_version,
                json_ascii(self.cosign_context),
                hex::encode(cosig.signature.as_bytes()),
            )
        });
        format!(
            r#"{{"value":{value},"message":"{}","context":"{}","signature":"{}","cosignature":{cosignature}}}"#,
            hex::encode(&self.message),
            json_ascii(self.context),
            hex::encode(self.vote.signature.as_bytes()),
        )
    }
}

/// A signing context as a JSON string's contents. Contexts are printable ASCII constants with no
/// quote or backslash (`keys::context`); anything else is written as `?`, never as JSON syntax.
fn json_ascii(context: &[u8]) -> String {
    context.iter().map(|&b| if b.is_ascii_graphic() && b != b'"' && b != b'\\' || b == b' ' { char::from(b) } else { '?' }).collect()
}

#[derive(Default)]
pub(super) struct Store(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    /// The first vote seen from each identity at each height, round and step.
    first: BTreeMap<(BftHeight64, u64, VoteKind, Id), Vote>,
    /// The heights at which each identity has a bundle recorded: one per identity and height,
    /// whatever its rounds, steps and values, so a member signing many values at a height writes
    /// one line to the log, not one per pair.
    recorded: BTreeSet<(BftHeight64, Id)>,
    /// The bundles kept in memory, oldest first.
    bundles: Vec<Bundle>,
    /// How many recorded bundles are no longer kept in memory (they are in the log).
    dropped: u64,
    /// The file each recorded bundle is appended to, if the host named one.
    log: Option<std::path::PathBuf>,
}

impl Store {
    /// Notes `vote`, whose signature verified under `member`'s roster key in `c`, and records a
    /// bundle when it signs another message than the first vote seen from `member`'s identity at
    /// its height, round and step.
    pub(super) fn observe(&self, c: &Config, member: &Member, vote: &Vote) {
        let v = vote.content;
        // An Enter vote names no value, so two at one round cannot conflict.
        if v.kind == VoteKind::Enter {
            return;
        }
        let key = (v.height, v.round, v.kind, member.identity);
        let mut inner = self.0.lock().unwrap();
        let Some(first) = inner.first.get(&key) else {
            let held = inner
                .first
                .range((v.height, 0, VoteKind::Enter, [0; 32])..)
                .take_while(|((height, ..), _)| *height == v.height)
                .filter(|((.., identity), _)| *identity == member.identity)
                .count();
            if held >= FIRST_VOTES_PER_IDENTITY {
                return;
            }
            inner.first.insert(key, vote.clone());
            inner.prune();
            return;
        };
        // Within one height the roster, and so the signer's position and the namespace, are fixed:
        // equal contents are one signed message.
        if first.content == v {
            return;
        }
        let first = first.clone();
        if inner.recorded.contains(&(v.height, member.identity)) {
            return;
        }
        let (Some(first_signed), Some(second_signed)) = (signed(c, first), signed(c, vote.clone())) else {
            return;
        };
        inner.recorded.insert((v.height, member.identity));
        tracing::warn!(
            name: "bft.equivocation",
            identity = %hex::encode(member.identity),
            height = v.height.0,
            round = v.round,
            kind = ?v.kind,
            "a finalizer signed two different votes at one height, round and step: an evidence bundle is recorded (export_bft_evidence writes it out)",
        );
        let bundle = Bundle {
            identity: member.identity,
            height: v.height,
            round: v.round,
            kind: v.kind,
            key_version: member.key_version,
            hot_key: member.hot_key.clone(),
            votes: [first_signed, second_signed],
        };
        let logged = inner.log.clone().map(|log| (log, bundle.to_json() + "\n"));
        inner.bundles.push(bundle);
        inner.prune_bundles();
        // Written before `observe` returns, so a restart right after loses nothing, but after the
        // lock is released, so readers of the bundles do not wait on the disk. Every bundle
        // recorded is written, kept in memory or not; at most one per identity and height, so the
        // blocking write is rare. What was recorded is not kept across a restart, so an
        // equivocation seen again after one is logged again.
        drop(inner);
        if let Some((log, line)) = logged {
            if let Err(error) = super::keys::blocking_safe(|| append(&log, line.as_bytes())) {
                tracing::error!(path = %log.display(), %error, "could not append an evidence bundle to the evidence log; it is kept in memory only");
            }
        }
    }

    pub(super) fn log_to(&self, path: Option<std::path::PathBuf>) {
        self.0.lock().unwrap().log = path;
    }

    pub(super) fn bundles(&self) -> Vec<Bundle> {
        self.0.lock().unwrap().bundles.clone()
    }

    pub(super) fn len(&self) -> usize {
        self.0.lock().unwrap().bundles.len()
    }

    pub(super) fn dropped(&self) -> u64 {
        self.0.lock().unwrap().dropped
    }
}

impl Inner {
    /// Drops first votes and recorded heights below the kept heights, then the lowest first votes while there
    /// are too many.
    fn prune(&mut self) {
        let Some(&(newest, ..)) = self.first.keys().next_back() else { return };
        let floor = newest.saturating_sub(HEIGHTS_KEPT - 1);
        while self.first.first_key_value().is_some_and(|(key, _)| key.0 < floor) || self.first.len() > FIRST_VOTES_KEPT {
            self.first.pop_first();
        }
        while self.recorded.first().is_some_and(|(height, _)| *height < floor) {
            self.recorded.pop_first();
        }
    }

    /// Drops kept bundles more than `BUNDLE_HEIGHTS_KEPT` below the newest one, then each
    /// identity's oldest past `BUNDLES_PER_IDENTITY`, then the lowest heights past `BUNDLES_KEPT`,
    /// counting each as dropped.
    fn prune_bundles(&mut self) {
        let Some(newest) = self.bundles.iter().map(|bundle| bundle.height).max() else { return };
        let floor = newest.saturating_sub(BUNDLE_HEIGHTS_KEPT);
        let before = self.bundles.len();
        self.bundles.retain(|bundle| bundle.height >= floor);
        // Newest first, so each identity keeps its newest; then back to oldest first.
        self.bundles.sort_by(|a, b| b.height.cmp(&a.height));
        let mut held: BTreeMap<Id, usize> = BTreeMap::new();
        self.bundles.retain(|bundle| {
            let n = held.entry(bundle.identity).or_default();
            *n += 1;
            *n <= BUNDLES_PER_IDENTITY
        });
        self.bundles.truncate(BUNDLES_KEPT);
        self.bundles.reverse();
        self.dropped += (before - self.bundles.len()) as u64;
    }
}

/// Appends `bytes` to the file at `path`, creating it and its directory if need be, and syncs it.
fn append(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_data()
}

/// `vote` with the bytes its signatures cover in `c`.
fn signed(c: &Config, vote: Vote) -> Option<SignedVote> {
    let (bytes, len, context, cosign_context) = vote_message(c, vote.content).ok()?;
    Some(SignedVote { vote, message: bytes[..len].to_vec(), context, cosign_context })
}
