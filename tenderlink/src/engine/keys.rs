//! Tenderlink's signing keys and signatures, through `zcash_primitives::bft::scheme`.
//!
//! A roster member is an identity with one hot key of a stated version. A node holds its
//! identity's hot keys ([`HotKeys`]): it signs with the version its roster entry names and, when
//! the decided BFT chain carries a newer one, co-signs with that too. Every signature binds a
//! context naming what it signs, so a vote's signature is never a proposal's or a hello's.
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicU64, Ordering},
};

use ed25519_zebra::{SigningKey, VerificationKeyBytes};
use zcash_primitives::bft::scheme::{
    self, MAX_TAGGED_SIGNATURE_BYTES, PublicKey, Scheme, SecretKey,
};

use super::{BftHeight64, Error, Id, Member, Result};

/// The BLAKE3 key-derivation context of [`single_key_identity`].
pub const SINGLE_KEY_IDENTITY_CONTEXT: &str = "Crosslink tenderlink single-key identity v1";

/// A name for an identity that holds one key and nothing else, for tests and benches: the hash of
/// the tagged key. Tenderlink takes identities as given, so nothing checks this one against a cold key;
/// a chain's identities come from cold keys (`zcash_primitives::bft::identity`).
pub fn single_key_identity(key: &PublicKey) -> Id {
    let mut identity = [0u8; 32];
    scheme::derive(SINGLE_KEY_IDENTITY_CONTEXT, &key.to_bytes(), &mut identity);
    identity
}

/// What each tenderlink signature signs. A co-signature signs the same message under its context with
/// `/cosign` appended, so neither can stand in for the other.
pub mod context {
    /// The chain verifies precommits under this context in certificates.
    pub const VOTE: &[u8] = zcash_primitives::bft::VOTE_SIGNATURE_CONTEXT;
    pub const VOTE_COSIGN: &[u8] = b"Crosslink/BFT/vote/v1/cosign";
    pub const ENTER: &[u8] = b"Crosslink/BFT/enter/v1";
    pub const ENTER_COSIGN: &[u8] = b"Crosslink/BFT/enter/v1/cosign";
    pub const PROPOSAL: &[u8] = b"Crosslink/BFT/proposal/v1";
    pub const PROPOSAL_COSIGN: &[u8] = b"Crosslink/BFT/proposal/v1/cosign";
    pub const MERKLE_PROPOSER: &[u8] = b"Crosslink/BFT/merkle-proposer/v1";
    pub const MERKLE_HOLDER: &[u8] = b"Crosslink/BFT/merkle-holder/v1";
    pub const HELLO: &[u8] = b"Crosslink/BFT/hello/v1";
}

/// A tagged signature, exactly as long as its scheme's: the tag, then the signature. One no longer
/// than a tagged Ed25519 signature is held inline, so decoding a frame of Ed25519 votes allocates
/// nothing for them, as tenderlink's wire decoder promises; a longer one is shared, so a vote or header
/// copied between tenderlink's stores costs a reference count, not the signature's bytes. A durable slot
/// still holds the longest this build can verify (`MAX_TAGGED_SIGNATURE_BYTES`), as the image's
/// layout is fixed.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Sig(SigBytes);

/// The tagged length of an Ed25519 signature: what [`Sig`] holds inline.
const INLINE_SIGNATURE_BYTES: usize = 65;

/// A signature's bytes, inline up to [`INLINE_SIGNATURE_BYTES`] and shared beyond: each length
/// has one form, so the derived equality compares bytes.
#[derive(Clone, PartialEq, Eq, Hash)]
enum SigBytes {
    Inline { len: u8, bytes: [u8; INLINE_SIGNATURE_BYTES] },
    Shared(Arc<[u8]>),
}

impl Sig {
    /// The signature in `bytes`, if they are exactly one tagged signature this build can hold.
    pub fn from_tagged(bytes: &[u8]) -> Option<Sig> {
        let len = Scheme::tagged_signature_len(*bytes.first()?)?;
        if bytes.len() != len || len > MAX_TAGGED_SIGNATURE_BYTES {
            return None;
        }
        if len <= INLINE_SIGNATURE_BYTES {
            let mut inline = [0; INLINE_SIGNATURE_BYTES];
            inline[..len].copy_from_slice(bytes);
            // usize to u8: at most INLINE_SIGNATURE_BYTES.
            Some(Sig(SigBytes::Inline { len: len as u8, bytes: inline }))
        } else {
            Some(Sig(SigBytes::Shared(Arc::from(bytes))))
        }
    }

    /// An Ed25519 signature of these bytes.
    pub fn ed25519(bytes: [u8; 64]) -> Sig {
        let mut inline = [0; INLINE_SIGNATURE_BYTES];
        inline[0] = Scheme::Ed25519 as u8;
        inline[1..].copy_from_slice(&bytes);
        Sig(SigBytes::Inline { len: 65, bytes: inline })
    }

    /// The tag, then the signature.
    pub fn as_bytes(&self) -> &[u8] {
        match &self.0 {
            SigBytes::Inline { len, bytes } => &bytes[..usize::from(*len)],
            SigBytes::Shared(bytes) => bytes,
        }
    }

    pub fn len(&self) -> usize {
        self.as_bytes().len()
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    pub fn scheme(&self) -> Scheme {
        Scheme::from_tag(self.as_bytes()[0]).expect("checked on construction")
    }

    /// Whether `key` signed `message` in `context`.
    pub fn verify(&self, key: &PublicKey, context: &[u8], message: &[u8]) -> bool {
        key.verify_tagged(context, message, self.as_bytes())
    }
}

/// Indexes the signature's bytes after its tag, so changing one keeps it a signature of its
/// scheme that fails to verify.
impl std::ops::Index<usize> for Sig {
    type Output = u8;
    fn index(&self, i: usize) -> &u8 {
        &self.as_bytes()[1..][i]
    }
}
impl std::ops::IndexMut<usize> for Sig {
    fn index_mut(&mut self, i: usize) -> &mut u8 {
        match &mut self.0 {
            SigBytes::Inline { len, bytes } => &mut bytes[1..usize::from(*len)][i],
            // Copies a shared signature first, so the copy a test changes is its own.
            SigBytes::Shared(bytes) => &mut Arc::make_mut(bytes)[1..][i],
        }
    }
}

impl std::fmt::Debug for Sig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Sig({:?}, {})", self.scheme(), hex::encode(&self.as_bytes()[1..9]))
    }
}

/// A co-signature by the signer's newest hot key, carried beside the signature its roster entry
/// names while the roster has yet to name the newer key. Certificates never carry it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CoSig {
    pub key_version: u64,
    pub signature: Sig,
}

/// The heights kept for each identity in [`KeyWatch`]'s record of verified votes.
const VOTES_VERIFIED_KEPT: usize = 64;

/// Assumption, kept by the runtime's `keep_verified_cosigs` on every frame it receives before the
/// engine sees it: a received vote's co-signature verified under the key [`KeyWatch`] held for its
/// version at its height, or was dropped. [`KeyWatch::refuses`] reads only the version a
/// co-signature names.
/// The two read the published keys at two instants, so a frame that arrives as the host sets new
/// keys can be checked under the old set and refused under the new: one frame per change, which
/// replay sends again.
pub(super) const ASSUME_COSIGS_VERIFIED_ON_ARRIVAL: () = ();

/// The newest hot key of each identity that one decided BFT chain carries, and the first height
/// whose votes are checked by them: the one after that chain's tip.
#[derive(Default)]
struct PublishedKeys {
    from_height: BftHeight64,
    keys: std::collections::HashMap<Id, (u64, PublicKey)>,
}

/// How many of the key sets the host set last [`Published`] keeps: how many decisions the host
/// can apply between two engine ticks and still have the engine's height checked by its own set.
const PUBLISHED_SETS_KEPT: usize = 8;

/// The key sets the host set last, oldest first, at most [`PUBLISHED_SETS_KEPT`], each from a
/// higher height than the one before. A vote of height `h` is checked by the keys of the decided
/// chain whose tip is `h - 1`, those its signer co-signs by: the newest set from `h` or below. The
/// host sets the next height's keys as it applies a decision, and may apply several before the
/// engine's next tick takes the tip, while the engine goes on taking frames of its own height. A
/// vote below every kept set's height, of a height the engine has long left, is checked by none.
#[derive(Default)]
struct Published {
    sets: std::collections::VecDeque<PublishedKeys>,
}

impl Published {
    fn at(&self, identity: &Id, height: BftHeight64) -> Option<&(u64, PublicKey)> {
        self.sets.iter().rev().find(|set| set.from_height <= height)?.keys.get(identity)
    }

    /// Keeps `set`, replacing any kept from its height or above: a set from a lower height than
    /// the newest follows a rollback of the decided chain, which the sets above it no longer
    /// describe.
    fn set(&mut self, set: PublishedKeys) {
        while self.sets.back().is_some_and(|newest| newest.from_height >= set.from_height) {
            self.sets.pop_back();
        }
        if self.sets.len() == PUBLISHED_SETS_KEPT {
            self.sets.pop_front();
        }
        self.sets.push_back(set);
    }
}

/// What one node's tenderlink runtime knows of other identities' hot keys, and counts of what it checked
/// with them. Held by the node's [`HotKeys`], which its runtime and its host share, so two nodes in
/// one process each have their own.
#[derive(Default)]
pub struct KeyWatch {
    /// The newest hot key of each identity that the decided BFT chain carries: in force at the
    /// newest PoW block whose header the decided tip holds. The host sets it as each decision is
    /// applied, for the heights above it, so every node checks a height's votes by the keys their
    /// signers co-sign by. Co-signatures are checked against it and old-key votes refused by it.
    /// Nothing is gossiped (PoC shortcut S7). The host reads the keys from a stake aggregate,
    /// which names staked identities only: a member that unbonded since its roster's snapshot is
    /// not here, so its votes are neither refused nor its co-signatures kept.
    published: std::sync::RwLock<Published>,
    cosignatures_verified: AtomicU64,
    cosignatures_stripped: AtomicU64,
    /// How many times a vote was not counted for lacking the newest key's co-signature: checks,
    /// not distinct votes (a refused outer vote is refused again in a group of the same frame).
    votes_refused: AtomicU64,
    /// How many times a proposal header was left out for lacking the newest key's co-signature.
    proposals_refused: AtomicU64,
    /// Equivocations seen, kept for the host to export.
    evidence: super::evidence::Store,
    /// For each identity, the latest heights at which one of its votes verified under the key its
    /// roster entry names, each with that key's version (oldest first). A measurement only: what
    /// a run reads to see each member's votes reach this node at every height, whichever
    /// precommits a certificate happened to keep.
    votes_verified: Mutex<std::collections::HashMap<Id, std::collections::VecDeque<(BftHeight64, u64)>>>,
}

impl KeyWatch {
    /// Sets the newest hot key of each identity the decided chain carries, by which votes of
    /// `from_height` (one above that chain's tip) and above are checked. Keys set for the same
    /// height or above are replaced; the last few sets for lower heights still check the heights
    /// below `from_height`, each from its own.
    pub fn set_published_hot_keys(&self, from_height: BftHeight64, keys: impl IntoIterator<Item = (Id, u64, PublicKey)>) {
        let keys = keys.into_iter().map(|(identity, version, key)| (identity, (version, key))).collect();
        self.published.write().unwrap().set(PublishedKeys { from_height, keys });
    }

    /// How many co-signatures have verified under a published key.
    pub fn cosignatures_verified(&self) -> u64 {
        self.cosignatures_verified.load(Ordering::Relaxed)
    }

    /// How many received co-signatures were dropped for not verifying under a published key.
    pub fn cosignatures_stripped(&self) -> u64 {
        self.cosignatures_stripped.load(Ordering::Relaxed)
    }

    /// How many times a received vote was not counted for lacking the newest key's co-signature.
    pub fn votes_refused(&self) -> u64 {
        self.votes_refused.load(Ordering::Relaxed)
    }

    /// How many times a received proposal header was left out for lacking the newest key's
    /// co-signature.
    pub fn proposals_refused(&self) -> u64 {
        self.proposals_refused.load(Ordering::Relaxed)
    }

    /// Appends each evidence bundle, as it is recorded, as one line of JSON
    /// ([`super::evidence::Bundle::to_json`]) to the file at `path`, creating it and its
    /// directory if need be and never truncating it, so a restart loses no evidence. `None`
    /// keeps bundles in memory only.
    pub fn log_evidence_to(&self, path: Option<std::path::PathBuf>) {
        self.evidence.log_to(path);
    }

    /// The equivocations kept in memory, oldest first: at most one per identity and height, each
    /// identity's newest few, at most a few hundred in all.
    pub fn evidence(&self) -> Vec<super::evidence::Bundle> {
        self.evidence.bundles()
    }

    /// How many equivocations are kept: [`KeyWatch::evidence`]'s length, without copying them.
    pub fn evidence_len(&self) -> usize {
        self.evidence.len()
    }

    /// How many recorded equivocations are no longer kept in memory: past each identity's newest
    /// few, a day of heights or a few hundred in all. Each is in the evidence log, if one is named.
    pub fn evidence_dropped(&self) -> u64 {
        self.evidence.dropped()
    }

    pub(super) fn observe_vote(&self, c: &super::Config, member: &Member, vote: &super::Vote) {
        self.evidence.observe(c, member, vote);
    }

    /// Whether a received vote by `member` at `height`, carrying `cosig`, is left uncounted:
    /// optimistic refusal (pq-plan, "Optimistic refusal with co-signing"). Once the decided chain
    /// below `height` carries a newer hot key for `member`'s identity than the roster names, a
    /// vote signed with the roster's key counts only with a co-signature by that newest key, so a
    /// thief holding the old key gets no vote counted, relayed or put into a certificate here,
    /// while the owner, who co-signs from the same decided chain, loses nothing. The vote stays
    /// valid by the chain's rule: this is local policy, as if the vote had not arrived. A node
    /// whose decided chain below `height` carries no newer key refuses nothing.
    pub(super) fn refuses(&self, member: &Member, height: BftHeight64, cosig: Option<&CoSig>) -> bool {
        let refused = self.lacks_newest_cosig(member, height, cosig);
        if refused {
            self.votes_refused.fetch_add(1, Ordering::Relaxed);
        }
        refused
    }

    /// As [`KeyWatch::refuses`], for a proposal header signed by `member` (the proposer): once the
    /// decided chain carries a newer key for its identity, a header signed with the roster's key
    /// is left out without a co-signature by the newest, so a thief holding the old key cannot
    /// propose at the heights the owner proposes (pq-plan, "Data formats for co-signing").
    pub(super) fn refuses_proposal(&self, member: &Member, height: BftHeight64, cosig: Option<&CoSig>) -> bool {
        let refused = self.lacks_newest_cosig(member, height, cosig);
        if refused {
            self.proposals_refused.fetch_add(1, Ordering::Relaxed);
        }
        refused
    }

    /// Whether the decided chain below `height` carries a newer hot key for `member`'s identity
    /// than the roster names, and `cosig` names another version than that one.
    fn lacks_newest_cosig(&self, member: &Member, height: BftHeight64, cosig: Option<&CoSig>) -> bool {
        let () = ASSUME_COSIGS_VERIFIED_ON_ARRIVAL;
        match self.published.read().unwrap().at(&member.identity, height) {
            Some((version, _)) if *version > member.key_version => cosig.map(|cosig| cosig.key_version) != Some(*version),
            _ => false,
        }
    }

    pub(super) fn note_vote_verified(&self, member: &Member, height: BftHeight64) {
        let mut verified = self.votes_verified.lock().unwrap();
        let heights = verified.entry(member.identity).or_default();
        if !heights.contains(&(height, member.key_version)) {
            if heights.len() == VOTES_VERIFIED_KEPT {
                heights.pop_front();
            }
            heights.push_back((height, member.key_version));
        }
    }

    /// Each identity a vote of which verified at `height`, with the version of the hot key it
    /// verified under (the highest, if more than one did), in no particular order. Only recent
    /// heights are kept.
    pub fn votes_verified_at(&self, height: BftHeight64) -> Vec<(Id, u64)> {
        let verified = self.votes_verified.lock().unwrap();
        verified
            .iter()
            .filter_map(|(identity, heights)| {
                heights.iter().filter(|(h, _)| *h == height).map(|(_, version)| *version).max().map(|version| (*identity, version))
            })
            .collect()
    }

    /// `cosig`, if it verifies for `member` at `height` (see [`CoSig::verify_for`]); otherwise
    /// none, counted.
    pub(super) fn kept_cosig(&self, cosig: Option<CoSig>, member: Option<&Member>, height: BftHeight64, context: &[u8], message: &[u8]) -> Option<CoSig> {
        let cosig = cosig?;
        if member.is_some_and(|member| cosig.verify_for(member, height, context, message, self)) {
            Some(cosig)
        } else {
            self.cosignatures_stripped.fetch_add(1, Ordering::Relaxed);
            None
        }
    }
}

impl CoSig {
    /// Whether this co-signature is worth keeping beside `member`'s signature at `height` on
    /// `message`: its version is newer than the one `member`'s roster entry names, it is the
    /// version `member`'s identity last published below `height` as `watch` knows it, and that
    /// published key made it under `context`. The signature does not cover the co-signature, so a
    /// relay can change, add or drop one at will: one that fails is dropped, and never decides
    /// whether what carried it is valid.
    pub fn verify_for(&self, member: &Member, height: BftHeight64, context: &[u8], message: &[u8], watch: &KeyWatch) -> bool {
        if self.key_version <= member.key_version {
            return false;
        }
        let published = watch.published.read().unwrap().at(&member.identity, height).cloned();
        match published {
            Some((version, key)) if version == self.key_version => {
                let verified = self.signature.verify(&key, context, message);
                if verified {
                    watch.cosignatures_verified.fetch_add(1, Ordering::Relaxed);
                }
                verified
            }
            _ => false,
        }
    }
}

/// A version's key once it is derived: `None` if the version has no key.
type Held = Arc<OnceLock<Option<(Arc<SecretKey>, PublicKey)>>>;

fn held(key: SecretKey) -> Held {
    let public = key.public_key();
    Arc::new(OnceLock::from(Some((Arc::new(key), public))))
}

struct Inner {
    identity: Id,
    /// Where keys of versions not yet held come from.
    seed: Option<(Scheme, [u8; 32])>,
    /// Each version's key, derived on first use. A BLINCS key takes seconds, so the lock is let go
    /// meanwhile: a node goes on voting with one key while it derives the next.
    keys: Mutex<Vec<(u64, Held)>>,
    /// The version these keys hold before any certificate: what `newest` falls back to.
    base: u64,
    newest: AtomicU64,
    /// One more than the version the decided chain last carried for this identity; zero while
    /// it carries none.
    published: AtomicU64,
    signed: AtomicU64,
    signing_nanos: AtomicU64,
    /// Hellos are counted apart from what the protocol signs: they follow connections.
    hellos_signed: AtomicU64,
    hello_signing_nanos: AtomicU64,
    /// The version the last signature made as a roster member was made with, and how many
    /// co-signatures these keys have made: what a run watches a rotation by.
    signed_as_version: AtomicU64,
    cosigned: AtomicU64,
    /// One more than the version `warn_unheld` last warned of; zero before any.
    unheld_warned: AtomicU64,
    /// One more than the published version `follow_published` last warned it does not derive;
    /// zero before any.
    underived_warned: AtomicU64,
    /// What the runtime signing with these keys knows of other identities' hot keys.
    watch: KeyWatch,
}

/// One identity's hot keys, by version. Cheap to clone: clones share keys and counters.
#[derive(Clone)]
pub struct HotKeys(Arc<Inner>);

impl HotKeys {
    /// The identity [`single_key_identity`] names after `key`, holding `key` as its version-0
    /// hot key. For tests and benches, where one key per finalizer is enough.
    pub fn single(key: SecretKey) -> HotKeys {
        HotKeys::with_key(single_key_identity(&key.public_key()), 0, key)
    }

    /// An identity holding one key, of version `key_version`.
    pub fn with_key(identity: Id, key_version: u64, key: SecretKey) -> HotKeys {
        HotKeys(Arc::new(Inner {
            identity,
            seed: None,
            keys: Mutex::new(vec![(key_version, held(key))]),
            base: key_version,
            newest: AtomicU64::new(key_version),
            published: AtomicU64::new(0),
            signed: AtomicU64::new(0),
            signing_nanos: AtomicU64::new(0),
            hellos_signed: AtomicU64::new(0),
            hello_signing_nanos: AtomicU64::new(0),
            signed_as_version: AtomicU64::new(0),
            cosigned: AtomicU64::new(0),
            unheld_warned: AtomicU64::new(0),
            underived_warned: AtomicU64::new(0),
            watch: KeyWatch::default(),
        }))
    }

    /// An identity whose version-`v` key is `SecretKey::derive(scheme, seed, v)`, derived when
    /// first used. `newest` is the version it co-signs with until [`HotKeys::follow_published`]
    /// says otherwise, and the one that falls back to.
    pub fn derived(identity: Id, scheme: Scheme, seed: [u8; 32], newest: u64) -> HotKeys {
        HotKeys(Arc::new(Inner {
            identity,
            seed: Some((scheme, seed)),
            keys: Mutex::new(Vec::new()),
            base: newest,
            newest: AtomicU64::new(newest),
            published: AtomicU64::new(0),
            signed: AtomicU64::new(0),
            signing_nanos: AtomicU64::new(0),
            hellos_signed: AtomicU64::new(0),
            hello_signing_nanos: AtomicU64::new(0),
            signed_as_version: AtomicU64::new(0),
            cosigned: AtomicU64::new(0),
            unheld_warned: AtomicU64::new(0),
            underived_warned: AtomicU64::new(0),
            watch: KeyWatch::default(),
        }))
    }

    pub fn identity(&self) -> Id {
        self.0.identity
    }

    /// What the runtime signing with these keys knows of other identities' hot keys, which its
    /// host keeps up to date.
    pub fn watch(&self) -> &KeyWatch {
        &self.0.watch
    }

    /// The version these keys co-sign with while the roster names an older one: the newest the
    /// decided chain carries for this identity (see [`HotKeys::follow_published`]).
    pub fn newest(&self) -> u64 {
        self.0.newest.load(Ordering::Acquire)
    }

    /// Makes the newest version the one `published` names when these keys derive the key it
    /// names, and otherwise the version these keys began with. The host passes the newest the
    /// decided chain carries for this identity, as each decision is applied: a certificate signed
    /// or mined but in no decided block names nothing here, so these keys co-sign only with a key
    /// every node at the height holds, as each sets its [`KeyWatch`] from the same decided chain.
    /// Returns the version before, when it changed.
    pub fn follow_published(&self, published: Option<(u64, &PublicKey)>) -> Option<u64> {
        self.0.published.store(published.map_or(0, |(version, _)| version.saturating_add(1)), Ordering::Release);
        let version = match published {
            Some((version, key)) if self.public_key(version).as_ref() == Some(key) => version,
            Some((version, key)) => {
                let warned = version.wrapping_add(1);
                if self.0.underived_warned.swap(warned, Ordering::Relaxed) != warned {
                    tracing::warn!(
                        key_version = version,
                        published = ?key.scheme(),
                        base = self.0.base,
                        "the decided chain carries a hot key for this node's identity that these keys do not derive: \
                         the node votes with no co-signature by it, so peers refuse its old-key votes",
                    );
                }
                self.0.base
            }
            None => self.0.base,
        };
        let before = self.0.newest.swap(version, Ordering::AcqRel);
        (before != version).then_some(before)
    }

    /// The version the decided chain carries for this identity, as [`HotKeys::follow_published`]
    /// was last told, whether or not these keys derive its key; None while it carries none.
    pub fn published(&self) -> Option<u64> {
        self.0.published.load(Ordering::Acquire).checked_sub(1)
    }

    /// How many signatures these keys have made, hellos aside.
    pub fn signatures(&self) -> u64 {
        self.0.signed.load(Ordering::Relaxed)
    }

    /// The version of the key the last signature as a roster member was made with.
    pub fn signed_as_version(&self) -> u64 {
        self.0.signed_as_version.load(Ordering::Relaxed)
    }

    /// How many co-signatures these keys have made.
    pub fn cosignatures(&self) -> u64 {
        self.0.cosigned.load(Ordering::Relaxed)
    }

    /// The wall time these keys have spent signing, deriving keys included and hellos aside.
    pub fn signing_time(&self) -> std::time::Duration {
        std::time::Duration::from_nanos(self.0.signing_nanos.load(Ordering::Relaxed))
    }

    /// How many hellos these keys have signed.
    pub fn hello_signatures(&self) -> u64 {
        self.0.hellos_signed.load(Ordering::Relaxed)
    }

    /// The wall time these keys have spent signing hellos, deriving keys included.
    pub fn hello_signing_time(&self) -> std::time::Duration {
        std::time::Duration::from_nanos(self.0.hello_signing_nanos.load(Ordering::Relaxed))
    }

    /// Holds `key` as the key of `key_version`, in place of deriving it. The caller answers for its
    /// being the key the seed gives.
    pub fn hold(&self, key_version: u64, key: SecretKey) {
        let mut keys = self.0.keys.lock().unwrap();
        keys.retain(|(version, _)| *version != key_version);
        keys.push((key_version, held(key)));
    }

    fn key(&self, version: u64) -> Option<(Arc<SecretKey>, PublicKey)> {
        let held = {
            let mut keys = self.0.keys.lock().unwrap();
            let known = keys.iter().find(|(v, _)| *v == version).map(|(_, held)| held.clone());
            known.unwrap_or_else(|| {
                let held = Held::default();
                keys.push((version, held.clone()));
                held
            })
        };
        if let Some(key) = held.get() {
            return key.clone();
        }
        // Every way to a key (signing, `signs_as`, `public_key`, a hello) passes here. A caller that
        // finds the key being derived waits for it.
        blocking_safe(|| {
            held.get_or_init(|| {
                let (scheme, seed) = self.0.seed?;
                let key = SecretKey::derive(scheme, &seed, u32::try_from(version).ok()?).ok()?;
                let public = key.public_key();
                Some((Arc::new(key), public))
            })
            .clone()
        })
    }

    pub fn public_key(&self, version: u64) -> Option<PublicKey> {
        self.key(version).map(|(_, public)| public)
    }

    /// Whether these keys can sign as `member`: its identity, and the key its entry names.
    pub fn signs_as(&self, member: &Member) -> bool {
        member.identity == self.identity()
            && self.public_key(member.key_version).as_ref() == Some(&member.hot_key)
    }

    /// Warns, once for each version in a row, that the roster names this identity with a hot
    /// key these keys do not hold, so the node signs nothing: the seed is not the one that
    /// certified the key.
    pub(super) fn warn_unheld(&self, member: &Member) {
        let warned = member.key_version.wrapping_add(1);
        if self.0.unheld_warned.swap(warned, Ordering::Relaxed) != warned {
            tracing::warn!(
                key_version = member.key_version,
                named = ?member.hot_key.scheme(),
                derived = ?self.public_key(member.key_version).map(|key| key.scheme()),
                "the roster names this node's identity with a hot key it does not hold: it signs nothing until a roster names one it holds",
            );
        }
    }

    pub fn sign(&self, version: u64, context: &[u8], message: &[u8]) -> Result<Sig> {
        let started = std::time::Instant::now();
        let (key, _) = self.key(version).ok_or(Error::Invalid)?;
        let signature = blocking_safe(|| key.sign(context, message)).map_err(|_| Error::Invalid)?;
        let (signed, signing_nanos) = if context == context::HELLO {
            (&self.0.hellos_signed, &self.0.hello_signing_nanos)
        } else {
            (&self.0.signed, &self.0.signing_nanos)
        };
        signed.fetch_add(1, Ordering::Relaxed);
        let nanos = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        signing_nanos.fetch_add(nanos, Ordering::Relaxed);
        Sig::from_tagged(&signature.to_bytes()).ok_or(Error::Invalid)
    }

    /// Signs as `member` with the key its entry names, and co-signs with the newest key when that
    /// is newer.
    pub fn sign_as(
        &self,
        member: &Member,
        context: &[u8],
        cosign_context: &[u8],
        message: &[u8],
    ) -> Result<(Sig, Option<CoSig>)> {
        if !self.signs_as(member) {
            return Err(Error::Invalid);
        }
        let signature = self.sign(member.key_version, context, message)?;
        self.0.signed_as_version.store(member.key_version, Ordering::Relaxed);
        let newest = self.newest();
        let cosig = if newest > member.key_version {
            self.0.cosigned.fetch_add(1, Ordering::Relaxed);
            Some(CoSig {
                key_version: newest,
                signature: self.sign(newest, cosign_context, message)?,
            })
        } else {
            None
        };
        Ok((signature, cosig))
    }
}

/// [`HotKeys::single`] of an Ed25519 key.
impl From<SigningKey> for HotKeys {
    fn from(key: SigningKey) -> HotKeys {
        HotKeys::single(SecretKey::Ed25519(key))
    }
}

impl From<&SigningKey> for HotKeys {
    fn from(key: &SigningKey) -> HotKeys {
        HotKeys::single(SecretKey::Ed25519(key.clone()))
    }
}

impl From<&HotKeys> for HotKeys {
    fn from(keys: &HotKeys) -> HotKeys {
        keys.clone()
    }
}

impl std::fmt::Debug for HotKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HotKeys({}, newest {})", hex::encode(self.identity()), self.newest())
    }
}

impl Member {
    /// The member [`HotKeys::single`] of `hot_key`'s secret signs as: the identity
    /// [`single_key_identity`] names after the key, which is its version 0.
    pub fn single(hot_key: PublicKey, weight: u64) -> Member {
        Member {
            identity: single_key_identity(&hot_key),
            hot_key,
            key_version: 0,
            weight,
        }
    }

    /// [`Member::single`] of an Ed25519 key's bytes.
    pub fn single_ed25519(public_key: [u8; 32], weight: u64) -> Member {
        Member::single(PublicKey::Ed25519(public_key), weight)
    }
}

/// Runs `work`, which may block (a BLINCS signature takes tens of milliseconds on every thread,
/// and making a BLINCS key takes seconds), where blocking is safe. On a worker
/// of a multi-thread tokio runtime, where tenderlink runs as a task of the node's runtime, it runs
/// under `block_in_place`, so the worker's other tasks move to another thread meanwhile; anywhere
/// else (a current-thread runtime, a plain thread) it runs directly, as the caller is the only
/// work there.
pub(crate) fn blocking_safe<R>(work: impl FnOnce() -> R) -> R {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => tokio::task::block_in_place(work),
        _ => work(),
    }
}

/// Whether `key` can verify anything: its Ed25519 part (the whole of an Ed25519 key, a hybrid
/// key's Ed25519 half) must be a valid point. Any BLINCS key can.
pub(super) fn usable(key: &PublicKey) -> bool {
    key.ed25519_part()
        .is_none_or(|part| ed25519_zebra::VerificationKey::try_from(VerificationKeyBytes::from(part)).is_ok())
}

