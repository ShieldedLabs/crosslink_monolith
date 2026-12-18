//! Local evidence of equivocation: two votes one identity signed at one height, round and step
//! that sign different messages (pq-plan, "Optimistic refusal with co-signing").
//!
//! A node keeps what it sees, in memory, and its host exports it on request. Nothing here goes on
//! chain or to peers, and nothing here decides whether a vote counts: the bundle only shows who
//! signed what, and which vote carried a co-signature by the identity's newest hot key.
//!
//! Duplicates and conflicts are judged by identity and signed message, never by signature bytes:
//! a hybrid hot key signs with randomness, so the same vote signed twice is two byte strings for
//! one message, and that is no equivocation.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use super::{Config, Id, Member, PublicKey, Vote, VoteKind, vote_message};

/// The heights whose first votes are kept, counting down from the newest seen. Only votes at the
/// engine's own height are checked (and so seen here), so the newest two cover a height and the
/// one before it while the engine moves on.
const HEIGHTS_KEPT: u64 = 2;

/// The most first votes kept for one identity at one height, across rounds and steps: an honest
/// member signs two a round, so this covers several rounds. A member can sign valid votes for
/// many rounds (only `check_round` bounds them), each up to two signatures long (about 16 KB with
/// Bonsai), so without this a flood would hold hundreds of MB; past it, that member's further
/// rounds at the height are not noted.
const FIRST_VOTES_PER_IDENTITY: usize = 8;

/// The most first votes kept, whatever their heights (100 members, two heights and
/// `FIRST_VOTES_PER_IDENTITY` stay below it). Above it the lowest are dropped first.
const FIRST_VOTES_KEPT: usize = 2048;

/// The most bundles kept. Later ones are counted, not kept: the first are as good evidence as any.
const BUNDLES_KEPT: usize = 256;

/// One vote of a bundle, with what its signatures cover, so it can be checked without D28.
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
    pub height: u64,
    pub round: u64,
    pub kind: VoteKind,
    /// The hot key the height's roster names for the identity, which signed both votes, and its
    /// version. A co-signature's key is the version it names.
    pub key_version: u64,
    pub hot_key: PublicKey,
    /// The vote seen first, then the one that conflicts with it.
    pub votes: [SignedVote; 2],
}

#[derive(Default)]
pub(super) struct Store(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    /// The first vote seen from each identity at each height, round and step.
    first: BTreeMap<(u64, u64, VoteKind, Id), Vote>,
    /// Each conflicting pair recorded, by the two values voted for (lower first), so that seeing a
    /// pair again records nothing.
    pairs: BTreeSet<(u64, u64, VoteKind, Id, Option<Id>, Option<Id>)>,
    bundles: Vec<Bundle>,
    dropped: u64,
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
        let (low, high) = if first.content.id <= v.id { (first.content.id, v.id) } else { (v.id, first.content.id) };
        if !inner.pairs.insert((v.height, v.round, v.kind, member.identity, low, high)) {
            return;
        }
        if inner.bundles.len() == BUNDLES_KEPT {
            inner.dropped += 1;
            return;
        }
        let (Some(first_signed), Some(second_signed)) = (signed(c, first), signed(c, vote.clone())) else {
            return;
        };
        tracing::warn!(
            name: "bft.equivocation",
            identity = %hex::encode(member.identity),
            height = v.height,
            round = v.round,
            kind = ?v.kind,
            "a finalizer signed two different votes at one height, round and step: an evidence bundle is recorded (export_bft_evidence writes it out)",
        );
        inner.bundles.push(Bundle {
            identity: member.identity,
            height: v.height,
            round: v.round,
            kind: v.kind,
            key_version: member.key_version,
            hot_key: member.hot_key.clone(),
            votes: [first_signed, second_signed],
        });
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
    /// Drops first votes and pairs below the kept heights, then the lowest first votes while there
    /// are too many.
    fn prune(&mut self) {
        let Some(&(newest, ..)) = self.first.keys().next_back() else { return };
        let floor = newest.saturating_sub(HEIGHTS_KEPT - 1);
        while self.first.first_key_value().is_some_and(|(key, _)| key.0 < floor) || self.first.len() > FIRST_VOTES_KEPT {
            self.first.pop_first();
        }
        while self.pairs.first().is_some_and(|pair| pair.0 < floor) {
            self.pairs.pop_first();
        }
    }
}

/// `vote` with the bytes its signatures cover in `c`.
fn signed(c: &Config, vote: Vote) -> Option<SignedVote> {
    let (bytes, len, context, cosign_context) = vote_message(c, vote.content).ok()?;
    Some(SignedVote { vote, message: bytes[..len].to_vec(), context, cosign_context })
}
