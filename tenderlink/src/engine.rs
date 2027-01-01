//! Tenderlink's consensus engine: a variant of Tendermint, weighted by stake, in bounded memory.
//!
//! The engine measures online time. The host supplies complete borrowed frames
//! and three-way validity results, and handles networking, body acquisition,
//! INIT agreement and the decided archive.
//!
//! `Storage` describes logical records. `durable::DurableStore` persists them
//! through `AtomicBlockStore`. A storage error poisons the engine. Recover
//! before reuse.
//!
//! Two CONFIG banks allow trusted roster replacement at a higher INIT.
//! The static-CONFIG proof and exact memory count cover only one roster.
//!
//! Workspace has three proposal slots, four certificate regions, three current
//! OWN rows, one own header, two current raw rows and O(N) reusable scalar
//! scratch. There is no round journal, future-vote bank or output queue. Use
//! configured/high-water Nmax and Bmax across accepted roster changes when
//! budgeting memory: the two CONFIG banks add O(Nmax) key/weight words, and Vec
//! capacities/allocator overhead mean these are logical role bounds, **not** an
//! exact byte/RSS bound or a fixed-size codec. Reject untrusted wire lengths
//! before allocating a `Frame`; this API only admits borrowed typed frames.
//! Receive indexing adds at most N+1 pairs of usize physical coordinates and
//! N+1 u64 cached weights (24*(N+1) payload bytes on 64-bit targets, plus two
//! Vec headers/capacity/allocator overhead). They contain no votes or bodies,
//! are reused across frames, and are cleared at RX release, INIT and recovery.
//! Accepted position access is O(1); conflicting-row weight preparation and
//! max-cut jump selection are O(N^2) worst case, not a claim of linear whole
//! receive work. Group duplicate checking and sparse-row traversal also remain
//! quadratic in the worst case. Signature verification stays <=N+2 per frame.
//!
//! Validity and acquisition are trusted host events tagged to retained copies
//! and current proposal opportunities. A retained determinate validity latch
//! cannot change via `validity`; a newly evaluated same-id network copy may
//! resolve a retained pending record to Valid without replacing its exact header.
//! `Sink::acquire` does not await: the host supplies locally ready candidates
//! before advancing online time if it relies on tenderlink's zero-time getValue premise.
//! Timer arithmetic uses checked u64 durations and fails closed at exhaustion;
//! the mathematical design's unbounded-round liveness is not claimed past that
//! finite integer domain. Transport admission/delivery and host INIT agreement
//! remain external assumptions.
pub use keys::{CoSig, HotKeys, KeyWatch, Sig, context, single_key_identity};
pub use zcash_primitives::bft::scheme::PublicKey;

pub use zcash_primitives::bft::BftHeight64;

pub type Id = [u8; 32];
pub type Round = u64;
/// A roster entry: who the finalizer is, and the hot key, of the version stated, that it signs
/// with at this height.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub identity: Id,
    pub hot_key: PublicKey,
    pub key_version: u64,
    pub weight: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeouts {
    pub propose: u64,
    pub prevote: u64,
    pub precommit: u64,
    pub inc_propose: u64,
    pub inc_prevote: u64,
    pub inc_precommit: u64,
}
impl Timeouts {
    /// Round `r`'s timeout in milliseconds: `kind` 0 is propose, 1 and 2 prevote, else precommit.
    pub fn at(self, kind: usize, r: Round) -> Result<u64> {
        // By the default timeouts a round this late lasts 79.5 seconds at most, about three blocks.
        // If they grew on, rounds would last minutes after hours of failed ones, and a network that
        // is well again would wait those minutes out.
        const LAST_LONGER_ROUND: Round = 40;
        let (base, inc) = match kind {
            0 => (self.propose, self.inc_propose),
            1 | 2 => (self.prevote, self.inc_prevote),
            _ => (self.precommit, self.inc_precommit),
        };
        base.checked_add(inc.checked_mul(r.min(LAST_LONGER_ROUND)).ok_or(Error::Exhausted)?)
            .ok_or(Error::Exhausted)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    domain: Id,
    members: Vec<Member>,
    total: u64,
    max_body: usize,
    rho: u64,
    timeouts: Timeouts,
    hash: Id,
    crosslink: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Config,
    Inactive,
    Storage,
    Corrupt,
    Invalid,
    Stale,
    Exhausted,
}
pub type Result<T> = std::result::Result<T, Error>;
impl Config {
    pub fn new(
        domain: Id,
        members: Vec<Member>,
        max_body: usize,
        rho: u64,
        timeouts: Timeouts,
    ) -> Result<Self> {
        Self::build(domain, members, max_body, rho, timeouts, false)
    }
    /// Use the existing chain's keyed block IDs and PV/PC signing contract.
    ///
    /// The host must derive the roster in active-chain order, weights and namespace
    /// from its agreed chain state at this height. Votes cannot bind the full config;
    /// ENTER and proposal headers still do. [`Config::proposer`] draws the proposers by weight.
    pub fn crosslink(
        namespace: Id,
        members: Vec<Member>,
        max_body: usize,
        rho: u64,
        timeouts: Timeouts,
    ) -> Result<Self> {
        Self::build(namespace, members, max_body, rho, timeouts, true)
    }
    fn build(
        domain: Id,
        members: Vec<Member>,
        max_body: usize,
        rho: u64,
        timeouts: Timeouts,
        crosslink: bool,
    ) -> Result<Self> {
        if members.is_empty()
            || members.len() > u32::MAX as usize
            || rho == 0
            || max_body == 0
            || !(timeouts.inc_propose > timeouts.inc_precommit
                && timeouts.inc_precommit > timeouts.inc_prevote
                && timeouts.inc_prevote > 0)
        {
            return Err(Error::Config);
        }
        let mut total = 0u64;
        for (i, m) in members.iter().enumerate() {
            if m.weight == 0
                || members[..i].iter().any(|x| x.identity == m.identity)
                || !keys::usable(&m.hot_key)
            {
                return Err(Error::Config);
            }
            total = total.checked_add(m.weight).ok_or(Error::Config)?;
        }
        total.checked_mul(3).ok_or(Error::Config)?;
        let mut h = blake3::Hasher::new();
        h.update(if crosslink {
            b"tenderlink/crosslink/config/v2"
        } else {
            b"tenderlink/config/v2"
        });
        h.update(&domain);
        for m in &members {
            h.update(&m.identity);
            h.update(&m.hot_key.to_bytes());
            h.update(&m.key_version.to_le_bytes());
            h.update(&m.weight.to_le_bytes());
        }
        h.update(&(max_body as u64).to_le_bytes());
        h.update(&rho.to_le_bytes());
        for t in [
            timeouts.propose,
            timeouts.prevote,
            timeouts.precommit,
            timeouts.inc_propose,
            timeouts.inc_prevote,
            timeouts.inc_precommit,
        ] {
            h.update(&t.to_le_bytes());
        }
        Ok(Self {
            domain,
            members,
            total,
            max_body,
            rho,
            timeouts,
            hash: *h.finalize().as_bytes(),
            crosslink,
        })
    }
    pub fn domain(&self) -> Id {
        self.domain
    }
    pub fn is_crosslink(&self) -> bool {
        self.crosslink
    }
    /// The TFC's hash in chain mode ([`zcash_primitives::bft::tfc_body_id`]), or the hash of
    /// opaque native bytes.
    pub fn body_id(&self, body: &[u8]) -> Id {
        if self.crosslink {
            zcash_primitives::bft::tfc_body_id(body).0
        } else {
            body_id(body)
        }
    }
    fn check_round(&self, round: Round) -> Result<()> {
        if self.crosslink && round > chain::MAX_ROUND {
            Err(Error::Exhausted)
        } else {
            Ok(())
        }
    }
    fn valid_id(&self, id: Id) -> bool {
        !self.crosslink || id != [0; 32]
    }
    pub fn max_body(&self) -> usize {
        self.max_body
    }
    pub fn rho(&self) -> u64 {
        self.rho
    }
    pub fn timeouts(&self) -> Timeouts {
        self.timeouts
    }
    /// The hot key the member whose identity is `identity` signs with.
    /// The identity and hot key of the member at `position`: its position in the host's roster,
    /// and its bit in a certificate's signer bitmap.
    pub fn signer_at(&self, position: usize) -> Option<(zcash_primitives::bft::PubKeyID, &PublicKey)> {
        self.members.get(position).map(|m| (zcash_primitives::bft::PubKeyID(m.identity), &m.hot_key))
    }
    pub fn members(&self) -> &[Member] {
        &self.members
    }
    pub fn total_weight(&self) -> u64 {
        self.total
    }
    pub fn hash(&self) -> Id {
        self.hash
    }
    pub fn quorum(&self, w: u64) -> bool {
        w <= self.total && 3 * w > 2 * self.total
    }
    pub fn witness(&self, w: u64) -> bool {
        w <= self.total && 3 * w > self.total
    }
    /// The seat that proposes round `r` of height `h`.
    ///
    /// Each height draws one order of all seats, by weight and without replacement, and repeats
    /// it every `n` rounds, so any `n` rounds in a row give each seat one turn. This runs the
    /// draws up to round `r`'s place in that order: one for round 0, at most `n`.
    ///
    /// The seats share out the line of weights in identity order. In roster order, which is by
    /// weight, one unit of weight could swap two near-equal seats' shares, and a proposer moves
    /// the next height's weights by the snapshot it picks.
    pub fn proposer(&self, h: BftHeight64, r: u64) -> usize {
        let turn = r % self.members.len() as u64;
        let mut undrawn: Vec<(Id, u64, usize)> =
            self.members.iter().enumerate().map(|(i, m)| (m.identity, m.weight, i)).collect();
        undrawn.sort_unstable();
        let mut left = self.total;
        let mut k = 0u64;
        loop {
            let mut hash = blake3::Hasher::new();
            hash.update(b"tenderlink/proposer/v1");
            hash.update(&self.domain);
            hash.update(&h.0.to_le_bytes());
            hash.update(&k.to_le_bytes());
            let hash = u128::from_le_bytes(hash.finalize().as_bytes()[..16].try_into().unwrap());
            let mut point = scale_draw(hash, left);
            let mut at = 0;
            while point >= undrawn[at].1 {
                point -= undrawn[at].1;
                at += 1;
            }
            let (_, weight, seat) = undrawn.remove(at);
            if k == turn {
                return seat;
            }
            left -= weight;
            k += 1;
        }
    }
}
/// `hash * left / 2^128`, rounded down: a point in `0..left`. A remainder modulo `left` would turn
/// a change of one unit of weight into an unrelated point.
fn scale_draw(hash: u128, left: u64) -> u64 {
    let left = u128::from(left);
    let low = (hash & u128::from(u64::MAX)) * left;
    (((hash >> 64) * left + (low >> 64)) >> 64) as u64
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum VoteKind {
    Enter,
    Prevote,
    Precommit,
}
impl VoteKind {
    fn index(self) -> usize {
        self as usize
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoteContent {
    pub height: BftHeight64,
    pub round: Round,
    pub kind: VoteKind,
    pub id: Option<Id>,
    pub signer: u32,
}
/// A signed vote. Its equality covers the content and the signature, not the co-signature, which
/// a relay may drop.
#[derive(Clone, Debug)]
pub struct Vote {
    pub content: VoteContent,
    pub signature: Sig,
    pub cosig: Option<CoSig>,
}
impl PartialEq for Vote {
    fn eq(&self, other: &Vote) -> bool {
        self.content == other.content && self.signature == other.signature
    }
}
impl Eq for Vote {}
fn vote_bytes(c: &Config, v: VoteContent) -> [u8; 133] {
    let mut b = [0; 133];
    b[..16].copy_from_slice(b"BFT/vote/v1\0\0\0\0\0");
    b[16..48].copy_from_slice(&c.hash);
    b[48..80].copy_from_slice(&c.domain);
    b[80..88].copy_from_slice(&v.height.0.to_le_bytes());
    b[88..96].copy_from_slice(&v.round.to_le_bytes());
    b[96] = v.kind as u8;
    b[97..101].copy_from_slice(&v.signer.to_le_bytes());
    // Hash the tagged id into a fixed tail; nil cannot alias an all-zero id.
    let mut h = blake3::Hasher::new();
    h.update(&[v.id.is_some() as u8]);
    if let Some(id) = v.id {
        h.update(&id);
    }
    b[101..].copy_from_slice(h.finalize().as_bytes());
    b
}
/// Signs as `member` when `key` can; otherwise with `key`'s newest key, which verifies as no
/// member's (callers that must sign as the member check first).
fn sign_for(
    key: &HotKeys,
    member: Option<&Member>,
    context: &[u8],
    cosign: &[u8],
    message: &[u8],
) -> Result<(Sig, Option<CoSig>)> {
    match member {
        Some(member) if key.signs_as(member) => key.sign_as(member, context, cosign, message),
        _ => Ok((key.sign(key.newest(), context, message)?, None)),
    }
}
/// The bytes a vote's signature covers, with their length, and its contexts (signature,
/// co-signature). A chain PREVOTE or PRECOMMIT signs the chain's vote bytes and namespace, which
/// a certificate's verifier recomputes; ENTER and native tenderlink votes sign tenderlink's own vote bytes.
fn vote_message(c: &Config, v: VoteContent) -> Result<([u8; 133], usize, &'static [u8], &'static [u8])> {
    let mut b = [0; 133];
    if c.crosslink && v.kind != VoteKind::Enter {
        let signed = zcash_primitives::bft::VoteNamespace(c.domain)
            .signed_vote_bytes(&chain::vote_bytes(c, v)?);
        b[..signed.len()].copy_from_slice(&signed);
        return Ok((b, signed.len(), context::VOTE, context::VOTE_COSIGN));
    }
    let (context, cosign) = if v.kind == VoteKind::Enter {
        (context::ENTER, context::ENTER_COSIGN)
    } else {
        (context::VOTE, context::VOTE_COSIGN)
    };
    Ok((vote_bytes(c, v), 133, context, cosign))
}
impl Vote {
    /// Convenience for trusted callers; use `try_sign` for fallible input.
    pub fn sign(config: &Config, key: impl Into<HotKeys>, content: VoteContent) -> Self {
        Self::try_sign(config, key, content).expect("valid tenderlink vote signing input")
    }
    /// Signs as the member `content` names, with the key its roster entry names, and co-signs
    /// with `key`'s newest key when that is newer. In chain mode the key must be that member's;
    /// native tenderlink signs with any key, so tests can make votes that fail to verify.
    pub fn try_sign(config: &Config, key: impl Into<HotKeys>, content: VoteContent) -> Result<Self> {
        let key = key.into();
        if config.crosslink {
            config.check_round(content.round)?;
            if content.id.is_some_and(|id| !config.valid_id(id))
                || (content.kind == VoteKind::Enter && content.id.is_some())
                || config
                    .members
                    .get(content.signer as usize)
                    .is_none_or(|m| !key.signs_as(m))
            {
                return Err(Error::Invalid);
            }
        }
        let (bytes, len, context, cosign) = vote_message(config, content)?;
        let (signature, cosig) = sign_for(
            &key,
            config.members.get(content.signer as usize),
            context,
            cosign,
            &bytes[..len],
        )?;
        Ok(Self {
            content,
            signature,
            cosig,
        })
    }
    /// Whether the signature is valid under the key the roster names, noted for
    /// [`votes_verified_at`] when it is. The co-signature plays no part:
    /// [`Vote::with_verified_cosig`] decides whether to keep it.
    pub fn verify(&self, c: &Config) -> bool {
        let v = self.content;
        if (v.kind == VoteKind::Enter && v.id.is_some())
            || c.check_round(v.round).is_err()
            || v.id.is_some_and(|id| !c.valid_id(id))
        {
            return false;
        }
        let Some(member) = c.members.get(v.signer as usize) else {
            return false;
        };
        let Ok((bytes, len, context, cosign)) = vote_message(c, v) else {
            return false;
        };
        self.signature.verify(&member.hot_key, context, &bytes[..len])
    }
    /// [`Vote::verify`], recording in `watch` that the signer's vote verified at its height, and
    /// noting it for equivocation evidence, whether or not it is then counted.
    pub fn verify_noting(&self, c: &Config, watch: &KeyWatch) -> bool {
        let verified = self.verify(c);
        if verified {
            if let Some(member) = c.members.get(self.content.signer as usize) {
                watch.note_vote_verified(member, self.content.height);
                watch.observe_vote(c, member, self);
            }
        }
        verified
    }
    /// The same vote, keeping its co-signature only if it verifies for its signer
    /// ([`CoSig::verify_for`]). Received votes pass through this before the engine sees them, so
    /// it stores and relays only co-signatures it checked.
    pub fn with_verified_cosig(&self, c: &Config, watch: &KeyWatch) -> Vote {
        if self.cosig.is_none() {
            return self.clone();
        }
        let member = c.members.get(self.content.signer as usize);
        let cosig = match vote_message(c, self.content) {
            Ok((bytes, len, _, cosign)) => watch.kept_cosig(self.cosig.clone(), member, self.content.height, cosign, &bytes[..len]),
            Err(_) => watch.kept_cosig(self.cosig.clone(), None, self.content.height, &[], &[]),
        };
        Vote { cosig, ..self.clone() }
    }
    /// The same vote without its co-signature, as a certificate carries it.
    pub fn without_cosig(&self) -> Vote {
        Vote {
            cosig: None,
            ..self.clone()
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProposalContent {
    pub height: BftHeight64,
    pub round: Round,
    pub valid_round: Option<Round>,
    pub id: Id,
    pub signer: u32,
}
/// A signed proposal header. Its identity and its equality cover the content and the signature,
/// not the co-signature, which a relay may drop.
#[derive(Clone, Debug)]
pub struct Header {
    pub content: ProposalContent,
    pub signature: Sig,
    pub cosig: Option<CoSig>,
}
impl PartialEq for Header {
    fn eq(&self, other: &Header) -> bool {
        self.content == other.content && self.signature == other.signature
    }
}
impl Eq for Header {}
fn header_bytes(c: &Config, p: ProposalContent) -> [u8; 133] {
    let mut b = [0; 133];
    b[..16].copy_from_slice(b"BFT/prop/v1\0\0\0\0\0");
    b[16..48].copy_from_slice(&c.hash);
    b[48..80].copy_from_slice(&c.domain);
    b[80..88].copy_from_slice(&p.height.0.to_le_bytes());
    b[88..96].copy_from_slice(&p.round.to_le_bytes());
    b[96] = p.valid_round.is_some() as u8;
    b[97..105].copy_from_slice(&p.valid_round.unwrap_or(0).to_le_bytes());
    b[105..].copy_from_slice(&p.id[..28]);
    // The full id is bound by an additional digest in Header::message.
    b
}
impl Header {
    fn message(c: &Config, p: ProposalContent) -> Id {
        let mut h = blake3::Hasher::new();
        h.update(&header_bytes(c, p));
        h.update(&p.id);
        h.update(&p.signer.to_le_bytes());
        *h.finalize().as_bytes()
    }
    /// Convenience for trusted callers; use `try_sign` for fallible input.
    pub fn sign(c: &Config, k: impl Into<HotKeys>, content: ProposalContent) -> Self {
        Self::try_sign(c, k, content).expect("valid tenderlink header signing input")
    }
    pub fn try_sign(c: &Config, k: impl Into<HotKeys>, content: ProposalContent) -> Result<Self> {
        c.check_round(content.round)?;
        if let Some(round) = content.valid_round {
            c.check_round(round)?;
        }
        if !c.valid_id(content.id) {
            return Err(Error::Invalid);
        }
        let (signature, cosig) = sign_for(
            &k.into(),
            c.members.get(content.signer as usize),
            context::PROPOSAL,
            context::PROPOSAL_COSIGN,
            &Self::message(c, content),
        )?;
        Ok(Self {
            content,
            signature,
            cosig,
        })
    }
    pub fn verify(&self, c: &Config) -> bool {
        let p = self.content;
        c.check_round(p.round).is_ok()
            && c.valid_id(p.id)
            && p.valid_round.is_none_or(|r| r < p.round)
            && p.signer as usize == c.proposer(p.height, p.round)
            && c.members.get(p.signer as usize).is_some_and(|m| {
                self.signature.verify(&m.hot_key, context::PROPOSAL, &Self::message(c, p))
            })
    }
    /// The same header, keeping its co-signature only if it verifies, as for a vote
    /// ([`Vote::with_verified_cosig`]).
    pub fn with_verified_cosig(&self, c: &Config, watch: &KeyWatch) -> Header {
        if self.cosig.is_none() {
            return self.clone();
        }
        let member = c.members.get(self.content.signer as usize);
        let cosig = watch.kept_cosig(self.cosig.clone(), member, self.content.height, context::PROPOSAL_COSIGN, &Self::message(c, self.content));
        Header { cosig, ..self.clone() }
    }
    pub fn identity(&self, c: &Config) -> Id {
        let mut h = blake3::Hasher::new();
        h.update(&Self::message(c, self.content));
        h.update(self.signature.as_bytes());
        *h.finalize().as_bytes()
    }
}
pub fn body_id(body: &[u8]) -> Id {
    *blake3::hash(body).as_bytes()
}
/// A host validity answer: yes or no. `Valid` is final for a body generation.
/// `Invalid` means "no" for any reason, including "not known yet" (a missing
/// block): the propose step prevotes nil on it at once, but it is not final, and
/// the body is asked again on later ticks so lines 36 and 49 can use a later
/// `Valid`. A body installed without an answer is stored as `Invalid` while the
/// host check that the install started is in flight (see `Engine::asking`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Valid,
    Invalid,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CertKind {
    Polka { round: Round, id: Id },
    Decision { round: Round, id: Id },
    Timeout { round: Round },
    Jump { round: Round },
    Row { round: Round, kind: VoteKind },
}
#[derive(Clone, Copy)]
pub enum Votes<'a> {
    Dense(&'a [Vote]),
    Rows(&'a [Option<Vote>]),
}
impl<'a> Votes<'a> {
    pub fn storage_len(self) -> usize {
        match self {
            Self::Dense(v) => v.len(),
            Self::Rows(v) => v.len(),
        }
    }
    pub fn len(self) -> usize {
        match self {
            Self::Dense(v) => v.len(),
            Self::Rows(v) => v.iter().filter(|x| x.is_some()).count(),
        }
    }
    pub fn is_empty(self) -> bool {
        self.len() == 0
    }
    pub fn iter(self) -> impl Iterator<Item = &'a Vote> {
        let (dense, rows) = match self {
            Self::Dense(v) => (v, &[][..]),
            Self::Rows(v) => (&[][..], v),
        };
        dense.iter().chain(rows.iter().filter_map(Option::as_ref))
    }
}
#[derive(Clone, Copy)]
pub struct Group<'a> {
    pub kind: CertKind,
    pub votes: Votes<'a>,
}
#[derive(Clone, Copy)]
pub struct Proposal<'a> {
    pub header: &'a Header,
    pub body: &'a [u8],
}
/// An immutable pair already checked at ingress. Only the engine constructs
/// this so the store can install a received proposal without hashing a large
/// body or verifying its signature twice.
pub struct VerifiedProposal<'a> {
    config: Id,
    proposal: Proposal<'a>,
}
impl VerifiedProposal<'_> {
    pub fn proposal(&self) -> Proposal<'_> {
        self.proposal
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    Ordinary,
    Dec,
}
#[derive(Clone, Copy)]
pub struct Frame<'a> {
    pub message: Message,
    pub outer: Option<&'a Vote>,
    pub proposal: Option<Proposal<'a>>,
    pub groups: &'a [Group<'a>],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    All,
    Peer(u32),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BodyTag {
    pub height: BftHeight64,
    pub header: Id,
    pub generation: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProposalTag {
    pub height: BftHeight64,
    pub round: Round,
}
/// Calls are synchronous and nonblocking. Borrowed data must not be retained.
/// `acquire` requests a fresh local candidate; `retry` retries retained validity
/// dependencies only on the persistent rho grid. Neither is a core await.
pub trait Sink {
    /// Run the local signer only while the host permits participation. None denotes
    /// a proposal header. A paused host may return Stale before invoking a proposal
    /// signer. This also covers recovery, ENTER and timeout votes for nil.
    /// A vote-signing error deactivates the engine; recover its durable state before retrying.
    fn with_signing_permit<T>(&self, _kind: Option<VoteKind>, sign: impl FnOnce() -> Result<T>) -> Result<T>
    where
        Self: Sized,
    {
        sign()
    }

    fn send(&mut self, target: Target, frame: Frame<'_>);
    fn decided(&mut self, height: BftHeight64, proposal: Proposal<'_>, certificate: Group<'_>);
    fn acquire(&mut self, _tag: ProposalTag) {}
    fn retry(&mut self, _tag: BodyTag, _proposal: Proposal<'_>) {}
    /// Whether this node votes for the valid `proposal` now: the voting rule of
    /// the protocol the engine runs under, which the host answers from its own
    /// view of the world. Validity is the same for every node and only "yes" is
    /// final, so that answer is kept; this one is one node's view at the moment
    /// it is asked, so the engine asks before every prevote and precommit for a
    /// value, on every pass that would cast one, and keeps no answer.
    ///
    /// The engine asks a proposer the same of its valid value before proposing it
    /// again. On a no it acquires a fresh value (`acquire`), and it keeps asking
    /// until the round has a proposal. Its lock and valid value stay.
    ///
    /// While the answer is no the engine waits, exactly as it would had the
    /// messages that call for the vote not reached it yet, and the step's
    /// timeout votes nil. Tendermint's rules are the same with it as without:
    /// it only delays what a node reacts to. A decision is not a vote, and the
    /// engine decides on a quorum of precommits without asking.
    fn votes_for(&mut self, _proposal: Proposal<'_>) -> bool {
        true
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    PreRound,
    Propose,
    Prevote,
    Precommit,
    Decided,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timer {
    pub active: bool,
    pub remaining: u64,
    pub height: BftHeight64,
    pub round: Round,
}
impl Timer {
    fn off(h: BftHeight64, r: Round) -> Self {
        Self {
            active: false,
            remaining: 0,
            height: h,
            round: r,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotRef {
    pub index: usize,
    pub header: Id,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionRef {
    pub index: usize,
    pub digest: Id,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Certified {
    pub proposal: SlotRef,
    pub certificate: RegionRef,
}
/// The start delay of a height that waits for `Engine::begin`.
pub const UNTIL_BEGUN: u64 = u64::MAX;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Descriptor {
    pub height: BftHeight64,
    pub config: Id,
    pub round: Round,
    pub step: Step,
    pub locked_round: Option<Round>,
    pub locked_id: Option<Id>,
    pub valid_round: Option<Round>,
    pub slot: Option<SlotRef>,
    pub justified: bool,
    pub vc: Option<Certified>,
    pub entry: Option<RegionRef>,
    pub pending: Option<Certified>,
    pub statuses: [Status; 3],
    pub body_generations: [u64; 3],
    pub next_generation: u64,
    pub timers: [Timer; 4],
    pub height_remaining: u64,
    pub grid_remaining: u64,
    pub intents: [Option<VoteContent>; 3],
    pub proposal_intent: Option<ProposalIntent>,
    pub proposal_published: bool,
}
impl Descriptor {
    fn references(&self, i: usize) -> bool {
        self.slot.is_some_and(|s| s.index == i)
            || self.vc.is_some_and(|s| s.proposal.index == i)
            || self.pending.is_some_and(|s| s.proposal.index == i)
    }
    fn reservation(&self) -> Option<usize> {
        self.proposal_intent
            .filter(|_| !self.proposal_published)
            .map(|p| p.slot)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProposalIntent {
    pub content: ProposalContent,
    pub slot: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionHeader {
    pub kind: CertKind,
    pub count: usize,
    pub digest: Id,
}
/// Scalar header for a staged per-height configuration bank.
#[derive(Clone, Copy, Debug)]
pub struct ConfigMeta {
    pub domain: Id,
    pub crosslink: bool,
    pub total: u64,
    pub count: usize,
    pub max_body: usize,
    pub rho: u64,
    pub timeouts: Timeouts,
}
/// Logical bounded-workspace/publication interface used by the core.
/// Applications need not implement physical row writes or a WAL; see
/// `AtomicBlockStore` for the physical API. Eager stores make each successful
/// mutation durable. An explicitly buffered store may acknowledge staged writes:
/// reads then expose the working copy, not necessarily the committed image.
/// `flush` must durably commit every prior write before signing or a checkpoint;
/// `flush_publication` commits all publication/authority changes before output.
/// Only validated countdown/grid progress may be omitted by the latter.
/// A body write may tear on failure only after clearing the old header.
/// Bodies precede header/intent/descriptor publication. `copy_body` copies a
/// retained body to an unreferenced slot without a core scratch body. A failed
/// mutation or barrier forbids further signing/output until recovery.
pub trait Storage {
    /// Make every prior staged mutation durable. Eager stores need no work.
    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
    /// Commit publication changes. Already-durable output may be replayed while
    /// countdown/grid progress alone is dirty. Other stores use a full flush.
    fn flush_publication(&mut self) -> Result<()> {
        self.flush()
    }
    /// Stage only elapsed-time bookkeeping. The default retains eager semantics;
    /// buffered overrides must reject every other descriptor change, including
    /// timer activation/identity changes and increases in countdowns (except the
    /// bounded periodic grid reset).
    fn write_progress_descriptor(&mut self, d: &Descriptor) -> Result<()> {
        self.write_descriptor(d)
    }
    fn config(&self) -> Option<&Config>;
    fn config_bank_hash(&self, bank: usize) -> Option<Id>;
    /// Clear only the unreferenced configuration bank and allocate its bounded
    /// roster rows. Metadata is a small atomic record; member rows are atomic.
    fn begin_config(&mut self, bank: usize, meta: ConfigMeta) -> Result<()>;
    fn write_config_member(&mut self, bank: usize, row: usize, member: Member) -> Result<()>;
    fn seal_config_bank(&mut self, bank: usize, hash: Id) -> Result<()>;
    fn seal_config(&mut self, c: &Config) -> Result<()> {
        if (0..2).any(|i| self.config_bank_hash(i) == Some(c.hash)) {
            return Ok(());
        }
        let current = self.descriptor().map(|d| d.config);
        let bank = (0..2)
            .find(|i| self.config_bank_hash(*i) != current || current.is_none())
            .ok_or(Error::Exhausted)?;
        self.begin_config(
            bank,
            ConfigMeta {
                domain: c.domain,
                crosslink: c.crosslink,
                total: c.total,
                count: c.members.len(),
                max_body: c.max_body,
                rho: c.rho,
                timeouts: c.timeouts,
            },
        )?;
        for (row, m) in c.members.iter().enumerate() {
            self.write_config_member(bank, row, m.clone())?;
        }
        self.seal_config_bank(bank, c.hash)
    }
    fn descriptor(&self) -> Option<&Descriptor>;
    fn write_descriptor(&mut self, d: &Descriptor) -> Result<()>;
    fn body(&self, slot: usize) -> &[u8];
    fn header(&self, slot: usize) -> Option<&Header>;
    /// Replacing or copying bytes must clear the destination header in the
    /// same write, including when the new bytes equal the old ones.
    fn write_body(&mut self, slot: usize, body: &[u8]) -> Result<()>;
    fn copy_body(&mut self, from: usize, to: usize) -> Result<()>;
    /// Only accept a signed header matching the bytes in this free slot.
    fn write_header(&mut self, slot: usize, header: Header) -> Result<()>;
    fn write_received(&mut self, slot: usize, checked: VerifiedProposal<'_>) -> Result<()> {
        let p = checked.proposal();
        self.write_body(slot, p.body)?;
        self.write_header(slot, p.header.clone())
    }
    /// Publish an own proposal's signed header and its descriptor together.
    /// Until then the slot holds only a body, even across a restart.
    fn publish_proposal(&mut self, d: &Descriptor, header: Header) -> Result<()>;
    fn region_header(&self, region: usize) -> Option<RegionHeader>;
    fn region_rows(&self, region: usize) -> &[Option<Vote>];
    fn write_region_row(&mut self, region: usize, row: usize, vote: Option<Vote>) -> Result<()>;
    fn write_region_header(&mut self, region: usize, header: RegionHeader) -> Result<()>;
    fn own(&self, kind: VoteKind) -> Option<&Vote>;
    fn write_own(&mut self, kind: VoteKind, vote: Vote) -> Result<()>;
    fn own_header(&self) -> Option<&Header>;
    fn write_own_header(&mut self, header: Header) -> Result<()>;
}

fn matches_body(store: &impl Storage, i: usize, h: &Header) -> bool {
    store.config().is_some_and(|c| {
        store
            .descriptor()
            .is_some_and(|d| d.height == h.content.height)
            && store.body(i).len() <= c.max_body
            && c.body_id(store.body(i)) == h.content.id
            && h.verify(c)
    })
}

/// Bounded reference storage and deterministic fail-before-write crash harness.
/// Applications must replace this with durable storage before using real keys.
#[derive(Clone)]
pub struct MemoryStore {
    configs: [Option<Config>; 2],
    sealed: [bool; 2],
    descriptor: Option<Descriptor>,
    bodies: [Vec<u8>; 3],
    // Boxed: a store moves by value.
    headers: Box<[Option<Header>; 3]>,
    regions: [Vec<Option<Vote>>; 4],
    region_headers: [Option<RegionHeader>; 4],
    own: Box<[Option<Vote>; 3]>,
    own_header: Box<Option<Header>>,
    pub writes: usize,
    pub fail_at: Option<usize>,
}
impl Default for MemoryStore {
    fn default() -> Self {
        Self {
            configs: [None, None],
            sealed: [false; 2],
            descriptor: None,
            bodies: std::array::from_fn(|_| Vec::new()),
            headers: Box::new(std::array::from_fn(|_| None)),
            regions: std::array::from_fn(|_| Vec::new()),
            region_headers: std::array::from_fn(|_| None),
            own: Box::new(std::array::from_fn(|_| None)),
            own_header: Box::new(None),
            writes: 0,
            fail_at: None,
        }
    }
}
impl MemoryStore {
    fn free_destination(&self, i: usize) -> Result<()> {
        if i >= 3
            || self
                .descriptor()
                .is_some_and(|d| d.references(i) || d.reservation() == Some(i))
        {
            return Err(Error::Corrupt);
        }
        Ok(())
    }
    fn write(&mut self) -> Result<()> {
        if self.fail_at == Some(self.writes) {
            return Err(Error::Storage);
        }
        self.writes += 1;
        Ok(())
    }
    pub fn clear_fault(&mut self) {
        self.fail_at = None;
    }
}
impl Storage for MemoryStore {
    fn config(&self) -> Option<&Config> {
        let wanted = self.descriptor.as_ref().map(|d| d.config);
        (0..2)
            .filter(|i| self.sealed[*i])
            .filter_map(|i| self.configs[i].as_ref())
            .find(|c| wanted.is_none_or(|h| c.hash == h))
    }
    fn config_bank_hash(&self, i: usize) -> Option<Id> {
        self.sealed[i].then(|| self.configs[i].as_ref().unwrap().hash)
    }
    fn begin_config(&mut self, i: usize, m: ConfigMeta) -> Result<()> {
        self.write()?;
        self.sealed[i] = false;
        self.configs[i] = Some(Config {
            domain: m.domain,
            crosslink: m.crosslink,
            members: vec![Member { identity: [0; 32], hot_key: PublicKey::Ed25519([0; 32]), key_version: 0, weight: 0 }; m.count],
            total: m.total,
            max_body: m.max_body,
            rho: m.rho,
            timeouts: m.timeouts,
            hash: [0; 32],
        });
        Ok(())
    }
    fn write_config_member(&mut self, i: usize, row: usize, m: Member) -> Result<()> {
        self.write()?;
        self.configs[i].as_mut().ok_or(Error::Corrupt)?.members[row] = m;
        Ok(())
    }
    fn seal_config_bank(&mut self, i: usize, h: Id) -> Result<()> {
        self.write()?;
        let c = self.configs[i].as_mut().ok_or(Error::Corrupt)?;
        let rebuilt = Config::build(
            c.domain,
            c.members.clone(),
            c.max_body,
            c.rho,
            c.timeouts,
            c.crosslink,
        )?;
        if rebuilt.hash != h || rebuilt.total != c.total {
            return Err(Error::Corrupt);
        }
        c.hash = h;
        self.sealed[i] = true;
        Ok(())
    }
    fn descriptor(&self) -> Option<&Descriptor> {
        self.descriptor.as_ref()
    }
    fn write_descriptor(&mut self, d: &Descriptor) -> Result<()> {
        self.write()?;
        #[cfg(test)]
        let audit_adoption = self.descriptor.as_ref().is_some_and(|old| {
            old.round == 1
                && old.step == Step::Prevote
                && d.step == Step::Precommit
                && std::env::var_os("CHOICE_REPLACEMENT_AUDIT").is_some()
        });
        #[cfg(test)]
        if audit_adoption {
            tests::agreement::audit_replacement_roles(self, "before");
        }
        let changed = self
            .descriptor
            .as_ref()
            .is_some_and(|old| old.height != d.height);
        self.descriptor = Some(d.clone());
        if changed && d.slot.is_none() && d.vc.is_none() && d.pending.is_none() && d.entry.is_none()
        {
            for body in &mut self.bodies {
                body.clear();
                body.shrink_to_fit();
            }
            *self.headers = std::array::from_fn(|_| None);
            self.region_headers = std::array::from_fn(|_| None);
            let n = self.config().ok_or(Error::Corrupt)?.members.len();
            for region in &mut self.regions {
                region.clear();
                region.resize(n, None);
                region.shrink_to_fit();
            }
        }
        #[cfg(test)]
        if audit_adoption {
            tests::agreement::audit_replacement_roles(self, "after");
        }
        Ok(())
    }
    fn body(&self, s: usize) -> &[u8] {
        &self.bodies[s]
    }
    fn header(&self, s: usize) -> Option<&Header> {
        self.headers[s].as_ref()
    }
    fn write_body(&mut self, s: usize, b: &[u8]) -> Result<()> {
        self.free_destination(s)?;
        if b.len() > self.config().ok_or(Error::Config)?.max_body {
            return Err(Error::Invalid);
        }
        self.write()?;
        self.headers[s] = None;
        self.bodies[s].clear();
        self.bodies[s].extend_from_slice(b);
        Ok(())
    }
    fn copy_body(&mut self, from: usize, to: usize) -> Result<()> {
        self.free_destination(to)?;
        if from == to || from >= 3 {
            return Err(Error::Corrupt);
        }
        #[cfg(test)]
        let copy_witness = std::env::var_os("RETENTION_AUDIT")
            .map(|_| (self.headers[to].is_some(), body_id(&self.bodies[from])));
        self.write()?;
        self.headers[to] = None;
        let [a, b, c] = &mut self.bodies;
        match (from, to) {
            (0, 1) => b.clone_from(a),
            (0, 2) => c.clone_from(a),
            (1, 0) => a.clone_from(b),
            (1, 2) => c.clone_from(b),
            (2, 0) => a.clone_from(c),
            (2, 1) => b.clone_from(c),
            _ => return Err(Error::Corrupt),
        }
        #[cfg(test)]
        if let Some((had_header, source_hash)) = copy_witness {
            eprintln!(
                "RETENTION_LIVE copy {from} {to} {had_header} {} {} {}",
                self.headers[to].is_some(),
                hex::encode(source_hash),
                hex::encode(body_id(&self.bodies[to])),
            );
        }
        Ok(())
    }
    fn write_header(&mut self, s: usize, h: Header) -> Result<()> {
        self.free_destination(s)?;
        if !matches_body(self, s, &h) {
            return Err(Error::Invalid);
        }
        self.write()?;
        self.headers[s] = Some(h);
        Ok(())
    }
    fn write_received(&mut self, s: usize, checked: VerifiedProposal<'_>) -> Result<()> {
        let p = checked.proposal;
        if !self
            .descriptor()
            .is_some_and(|d| d.config == checked.config && d.height == p.header.content.height)
        {
            return Err(Error::Corrupt);
        }
        #[cfg(test)]
        let audit_reuse = self.header(s).is_some()
            && std::env::var_os("CHOICE_REPLACEMENT_AUDIT").is_some();
        #[cfg(test)]
        if audit_reuse {
            tests::agreement::audit_reused_slot(self, s, "before");
        }
        self.write_body(s, p.body)?;
        self.headers[s] = Some(p.header.clone());
        #[cfg(test)]
        if audit_reuse {
            tests::agreement::audit_reused_slot(self, s, "after");
        }
        Ok(())
    }
    fn publish_proposal(&mut self, d: &Descriptor, header: Header) -> Result<()> {
        let old = self.descriptor().ok_or(Error::Corrupt)?;
        let s = old.reservation().ok_or(Error::Corrupt)?;
        let c = self.config().ok_or(Error::Corrupt)?;
        if s >= 3
            || old.references(s)
            || self.header(s).is_some()
            || old.config != d.config
            || old.height != d.height
            || old.round != d.round
            || d.round != header.content.round
            || !d.proposal_published
            || d.proposal_intent != old.proposal_intent
            || d.proposal_intent.map(|p| p.content) != Some(header.content)
            || self.own_header() != Some(&header)
            || !matches_body(self, s, &header)
            || d.slot
                != Some(SlotRef {
                    index: s,
                    header: header.identity(c),
                })
        {
            return Err(Error::Corrupt);
        }
        self.write_descriptor(d)?;
        self.headers[s] = Some(header);
        Ok(())
    }
    fn region_header(&self, r: usize) -> Option<RegionHeader> {
        self.region_headers[r]
    }
    fn region_rows(&self, r: usize) -> &[Option<Vote>] {
        let n = self.config().map_or(0, |c| c.members.len());
        &self.regions[r][..n.min(self.regions[r].len())]
    }
    fn write_region_row(&mut self, r: usize, i: usize, v: Option<Vote>) -> Result<()> {
        self.write()?;
        let n = self.config().ok_or(Error::Config)?.members.len();
        self.regions[r].resize(n, None);
        self.regions[r][i] = v;
        Ok(())
    }
    fn write_region_header(&mut self, r: usize, h: RegionHeader) -> Result<()> {
        self.write()?;
        self.region_headers[r] = Some(h);
        Ok(())
    }
    fn own(&self, k: VoteKind) -> Option<&Vote> {
        self.own[k.index()].as_ref()
    }
    fn write_own(&mut self, k: VoteKind, v: Vote) -> Result<()> {
        self.write()?;
        self.own[k.index()] = Some(v);
        Ok(())
    }
    fn own_header(&self) -> Option<&Header> {
        (*self.own_header).as_ref()
    }
    fn write_own_header(&mut self, h: Header) -> Result<()> {
        self.write()?;
        *self.own_header = Some(h);
        Ok(())
    }
}

/// Volatile public emission policy (not persisted, not consensus). `Reference`
/// is the default and the policy after `recover`: every vote carries its
/// evidence. `CompactLive` makes only live state-transition votes (initial and
/// transition ENTER/PREVOTE/PRECOMMIT) bare signed votes; proposer proposals,
/// reactive replies and every periodic rho replay (and recovery replay) remain
/// the complete reference frames, so loss is repaired by the existing grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Emission {
    #[default]
    Reference,
    CompactLive,
    /// Guided-only: every automatic (unsolicited) network emission is a bare
    /// signed ENTER/PREVOTE/PRECOMMIT to everyone (live, periodic rho replay
    /// and recovery replay). Proposals, groups and DEC are never sent
    /// automatically; complete frames leave only through `Engine::serve`.
    Guided,
}
pub struct Engine<S: Storage> {
    emission: Emission,
    store: S,
    key: HotKeys,
    me: usize,
    active: bool,
    pv: Vec<Option<Vote>>,
    pc: Vec<Option<Vote>>,
    replied: Vec<bool>,
    selected: Vec<Option<usize>>,
    group_ok: Vec<bool>,
    outer_ok: bool,
    // Physical (group, row) coordinates, not vote copies. Sparse Rows keep
    // their physical row index; outer position zero uses a dummy coordinate.
    rx_positions: Vec<(usize, usize)>,
    /// Beside each of `rx_positions`: whether optimistic refusal left that vote out on arrival
    /// (`KeyWatch::refuses`), so it is not an accepted vote though its group is valid.
    rx_refused: Vec<bool>,
    rx_weights: Vec<u64>,
    acquiring: bool,
    /// A newly installed body awaits its first answer. Until then, the propose
    /// step ignores the stored `Invalid` unless a voting deadline forces nil.
    /// The answer, retirement or restart clears this volatile flag.
    asking: [bool; 3],
}
#[derive(Clone, Copy, Debug)]
enum BodyAllocation {
    Candidate,
    Current,
    Decision,
    #[cfg(test)]
    Fixture,
}

impl<S: Storage> Engine<S> {
    /// Attach a sealed or empty store. Use `recover` for an existing DESC;
    /// `boot` rejects one so a restart cannot accidentally act as fresh INIT.
    pub fn boot(mut store: S, key: impl Into<HotKeys>, config: Config) -> Result<Self> {
        if store.descriptor().is_some() {
            return Err(Error::Stale);
        }
        store.seal_config(&config)?;
        Self::attach(store, key.into())
    }
    fn attach(store: S, key: HotKeys) -> Result<Self> {
        let c = store.config().ok_or(Error::Config)?;
        let me = local_member(c, &key);
        let n = c.members.len();
        Ok(Self {
            emission: Emission::Reference,
            store,
            key,
            me,
            active: true,
            pv: vec![None; n],
            pc: vec![None; n],
            replied: vec![false; n],
            selected: vec![None; n],
            group_ok: vec![false; n + 1],
            outer_ok: false,
            rx_positions: Vec::with_capacity(n + 1),
            rx_refused: Vec::with_capacity(n + 1),
            rx_weights: Vec::with_capacity(n + 1),
            acquiring: false,
            asking: [false; 3],
        })
    }
    pub fn emission(&self) -> Emission {
        self.emission
    }
    pub fn set_emission(&mut self, emission: Emission) {
        self.emission = emission;
    }
    pub fn storage(&self) -> &S {
        &self.store
    }
    /// Take the working store without flushing. For durable recovery, discard
    /// this working copy via `DurableStore::into_backend` and reopen the backend
    /// first; a buffered or poisoned working image is not a committed snapshot.
    pub fn into_storage(self) -> S {
        self.store
    }
    pub fn view(&self) -> Option<&Descriptor> {
        self.store.descriptor()
    }
    pub fn prevotes(&self) -> &[Option<Vote>] {
        &self.pv
    }
    pub fn precommits(&self) -> &[Option<Vote>] {
        &self.pc
    }
    pub fn is_active(&self) -> bool {
        self.active
    }
    pub fn local_index(&self) -> Option<usize> {
        (self.me != usize::MAX).then_some(self.me)
    }
    fn c(&self) -> &Config {
        self.store.config().expect("sealed CONFIG")
    }
    fn keys(&self) -> &HotKeys {
        &self.key
    }
    fn d(&self) -> &Descriptor {
        self.store.descriptor().expect("initialized DESC")
    }
    fn check(&self) -> Result<()> {
        if !self.active {
            Err(Error::Inactive)
        } else if self.store.descriptor().is_none() {
            Err(Error::Stale)
        } else {
            Ok(())
        }
    }
    /// Persist every staged write, including elapsed-time bookkeeping. Any error
    /// deactivates the engine; reopen the backend before recovery (never retry).
    pub fn checkpoint(&mut self) -> Result<()> {
        if !self.active {
            return Err(Error::Inactive);
        }
        let r = self.store.flush().map_err(|_| Error::Storage);
        self.finish(r)
    }
    /// Fence host/network publication from borrowed views. Unlike `checkpoint`,
    /// this may leave countdown/grid-only progress staged for a periodic flush.
    pub fn publication_checkpoint(&mut self) -> Result<()> {
        if !self.active {
            return Err(Error::Inactive);
        }
        let r = self.store.flush_publication().map_err(|_| Error::Storage);
        self.finish(r)
    }
    fn commit(&mut self, d: Descriptor) -> Result<()> {
        self.commit_with_header(d, None)
    }
    fn commit_with_header(&mut self, d: Descriptor, header: Option<Header>) -> Result<()> {
        let prior = self.observe_before(&d);
        match header {
            Some(h) => self.store.publish_proposal(&d, h)?,
            None => self.store.write_descriptor(&d)?,
        }
        self.observe_retention("Commit", None);
        if let Some(prior) = prior {
            self.observe_change(&prior);
        }
        Ok(())
    }
    fn commit_progress(&mut self, d: Descriptor, elapsed: u64) -> Result<()> {
        let prior = self.before_timers();
        self.store.write_progress_descriptor(&d)?;
        self.observe_timers("Tick", prior, elapsed);
        Ok(())
    }
    fn finish<T>(&mut self, r: Result<T>) -> Result<T> {
        if matches!(r, Err(Error::Storage | Error::Corrupt | Error::Exhausted)) {
            self.active = false;
        }
        r
    }
    /// Takes up a height. Its round 0 starts after `tau`, or once `begin` is called where `tau`
    /// is `UNTIL_BEGUN`. A waiting engine signs nothing. It keeps the proposal, prevotes and
    /// precommits of round 0 that arrive, and can decide on a decision message.
    pub fn init(
        &mut self,
        config: &Config,
        height: BftHeight64,
        tau: u64,
        sink: &mut impl Sink,
    ) -> Result<bool> {
        let r = self.init_inner(config, height, tau, sink);
        self.finish(r)
    }
    /// Starts round 0 of a height that still waits for it, and does nothing at any other.
    pub fn begin(&mut self, sink: &mut impl Sink) -> Result<()> {
        let r = self.begin_inner(sink);
        self.finish(r)
    }
    fn begin_inner(&mut self, sink: &mut impl Sink) -> Result<()> {
        self.check()?;
        self.drive(sink)?;
        if self.d().step == Step::PreRound {
            self.start(0, None, true, sink)?;
            self.drive(sink)?;
        }
        Ok(())
    }
    fn init_inner(
        &mut self,
        config: &Config,
        height: BftHeight64,
        tau: u64,
        sink: &mut impl Sink,
    ) -> Result<bool> {
        if !self.active {
            return Err(Error::Inactive);
        }
        if self.store.descriptor().is_some_and(|d| height <= d.height) {
            return Ok(false);
        }
        self.store.seal_config(config)?;
        // Preserve the existing grid without postponing service past the new
        // height's period when trusted INIT changes retransmission parameters.
        let grid = self
            .store
            .descriptor()
            .map_or(config.rho, |d| d.grid_remaining.min(config.rho));
        let d = Descriptor {
            height,
            config: config.hash,
            round: 0,
            step: Step::PreRound,
            locked_round: None,
            locked_id: None,
            valid_round: None,
            slot: None,
            justified: false,
            vc: None,
            entry: None,
            pending: None,
            statuses: [Status::Invalid; 3],
            body_generations: [0; 3],
            next_generation: 1,
            timers: [Timer::off(height, 0); 4],
            height_remaining: tau,
            grid_remaining: grid,
            intents: [None; 3],
            proposal_intent: None,
            proposal_published: false,
        };
        self.commit(d)?;
        self.me = local_member(self.c(), &self.key);
        let n = self.c().members.len();
        self.pv.resize(n, None);
        self.pc.resize(n, None);
        self.replied.resize(n, false);
        self.selected.resize(n, None);
        self.group_ok.resize(n + 1, false);
        self.pv.shrink_to_fit();
        self.pc.shrink_to_fit();
        self.replied.shrink_to_fit();
        self.selected.shrink_to_fit();
        self.group_ok.shrink_to_fit();
        self.clear_volatile();
        self.clear_rx();
        // Keep scalar scratch bounded by the new roster, including on shrink.
        self.rx_positions.shrink_to(n + 1);
        self.rx_refused.shrink_to(n + 1);
        self.rx_weights.shrink_to(n + 1);
        self.rx_positions.reserve(n + 1);
        self.rx_refused.reserve(n + 1);
        self.rx_weights.reserve(n + 1);
        self.observe_height(height, config, tau);
        if tau == 0 {
            self.start(0, None, true, sink)?;
        }
        self.drive(sink)?;
        // INIT retires old signing authority even with tau > 0 or no local key.
        self.checkpoint()?;
        Ok(true)
    }
    fn clear_volatile(&mut self) {
        self.pv.fill(None);
        self.pc.fill(None);
        self.replied.fill(false);
        self.selected.fill(None);
        self.acquiring = false;
        self.asking = [false; 3];
    }
    fn proposal(&self, s: SlotRef) -> Proposal<'_> {
        Proposal {
            header: self.store.header(s.index).expect("published header"),
            body: self.store.body(s.index),
        }
    }
    fn group(&self, r: RegionRef) -> Group<'_> {
        Group {
            kind: self
                .store
                .region_header(r.index)
                .expect("published region")
                .kind,
            votes: Votes::Rows(self.store.region_rows(r.index)),
        }
    }
    fn slot_free(&self, site: BodyAllocation) -> Result<usize> {
        let d = self.d();
        let reserved = d.reservation();
        let slot = (0..3).find(|&i| Some(i) != reserved && !self.slot_referenced(i));
        self.observe_body_slot(site, slot);
        slot.ok_or(Error::Exhausted)
    }
    // An unused complete pair can be overwritten. Only live references
    // qualify for sharing, and an unsigned reservation is always exclusive.
    fn slot_referenced(&self, i: usize) -> bool {
        self.d().references(i)
    }
    fn region_free(&self) -> Result<usize> {
        let d = self.d();
        let region = (0..4).find(|i| {
            !d.entry.is_some_and(|r| r.index == *i)
                && !d.vc.is_some_and(|s| s.certificate.index == *i)
                && !d.pending.is_some_and(|s| s.certificate.index == *i)
        });
        self.observe_certificate_slot(region);
        region.ok_or(Error::Exhausted)
    }
    fn current(&self, v: &Vote) -> bool {
        let d = self.d();
        v.content.height == d.height && v.content.round == d.round
    }
    fn own_current(&self, k: VoteKind) -> Option<&Vote> {
        self.store.own(k).filter(|v| self.current(v))
    }
    fn row_weight(&self, k: VoteKind, id: Option<Option<Id>>) -> u64 {
        let row = if k == VoteKind::Prevote {
            &self.pv
        } else {
            &self.pc
        };
        row.iter()
            .flatten()
            .filter(|v| id.is_none_or(|id| v.content.id == id))
            .map(|v| self.c().members[v.content.signer as usize].weight)
            .sum()
    }
    fn insert_own(&mut self, v: Vote) {
        if self.me == usize::MAX {
            return;
        }
        match v.content.kind {
            VoteKind::Prevote => self.pv[self.me] = Some(v),
            VoteKind::Precommit => self.pc[self.me] = Some(v),
            _ => {}
        }
    }
    fn materialize(&mut self, k: VoteKind, sink: &impl Sink) -> Result<()> {
        if self.me == usize::MAX {
            // Observers also retain entry/lock transitions without signer output.
            return self.publication_checkpoint();
        }
        let Some(intent) = self.d().intents[k.index()] else {
            return Ok(());
        };
        if intent.height != self.d().height
            || intent.round != self.d().round
            || intent.kind != k
            || intent.signer as usize != self.me
            || (k == VoteKind::Enter && intent.id.is_some())
        {
            return Err(Error::Corrupt);
        }
        let v = match self.own_current(k) {
            Some(v) if v.content == intent => v.clone(),
            Some(_) => return Err(Error::Corrupt),
            None => {
                // The complete intent/lock/evidence image must precede signing,
                // not merely precede emission of the resulting OWN record.
                self.checkpoint()?;
                let signed = sink.with_signing_permit(Some(k), || {
                    observe::signing_call(self.d(), intent);
                    let vote = Vote::try_sign(self.c(), &self.key, intent)?;
                    if matches!(k, VoteKind::Prevote | VoteKind::Precommit) {
                        network_trace::finality::feedback(|| format!(
                            "{} {} {} {} {} {}",
                            if k == VoteKind::Prevote { "SignedPrevote" } else { "SignedPrecommit" },
                            network_trace::choice::value(Some(self.c().hash())),
                            vote.content.height.0,
                            vote.content.round,
                            vote.content.signer,
                            network_trace::choice::value(vote.content.id),
                        ));
                    }
                    observe::signed_vote("Signed", &vote);
                    Ok(vote)
                });
                let v = match signed {
                    Ok(v) => v,
                    Err(error) => {
                        // The callback may fail after signing. Its durable intent must
                        // survive, and only recovery may finish that pending choice.
                        self.active = false;
                        return Err(error);
                    }
                };
                self.store.write_own(k, v.clone())?;
                self.observe_signed(&v);
                v
            }
        };
        self.insert_own(v);
        Ok(())
    }
    fn vote(&mut self, k: VoteKind, id: Option<Id>, sink: &mut impl Sink) -> Result<()> {
        if self.d().step == Step::PreRound || self.d().step == Step::Decided {
            return Err(Error::Corrupt);
        }
        if self.me == usize::MAX {
            let mut d = self.d().clone();
            match k {
                VoteKind::Prevote => d.step = Step::Prevote,
                VoteKind::Precommit => d.step = Step::Precommit,
                _ => {}
            }
            self.commit(d)?;
            return Ok(());
        }
        if let Some(old) = self.d().intents[k.index()] {
            if old.id != id {
                return Err(Error::Corrupt);
            }
            return Ok(());
        }
        let mut d = self.d().clone();
        d.intents[k.index()] = Some(VoteContent {
            height: d.height,
            round: d.round,
            kind: k,
            id,
            signer: self.me as u32,
        });
        self.commit(d)?;
        self.materialize(k, sink)?;
        let mut d = self.d().clone();
        match k {
            VoteKind::Prevote => d.step = Step::Prevote,
            VoteKind::Precommit => d.step = Step::Precommit,
            _ => {}
        }
        self.commit(d)?;
        self.emit_vote(k, Target::All, sink)?;
        Ok(())
    }
    /// Live state-transition emission, subject to the volatile policy.
    fn emit_vote(&mut self, k: VoteKind, target: Target, sink: &mut impl Sink) -> Result<()> {
        self.publication_checkpoint()?;
        if self.emission != Emission::Reference {
            let Some(v) = self.own_current(k) else {
                return Ok(());
            };
            observe::signed_vote("Publish", v);
            sink.send(
                target,
                Frame {
                    message: Message::Ordinary,
                    outer: Some(v),
                    proposal: None,
                    groups: &[],
                },
            );
            return Ok(());
        }
        self.emit_vote_complete(k, target, sink)
    }
    /// Periodic rho and recovery replay: the complete reference frame, except
    /// that Guided replays the bare current own vote.
    fn emit_replay(&mut self, k: VoteKind, sink: &mut impl Sink) -> Result<()> {
        if self.emission == Emission::Guided {
            self.emit_vote(k, Target::All, sink)
        } else {
            self.emit_vote_complete(k, Target::All, sink)
        }
    }
    /// Complete evidence frame (reference replay and targeted service); not
    /// affected by the CompactLive policy.
    fn emit_vote_complete(
        &mut self,
        k: VoteKind,
        target: Target,
        sink: &mut impl Sink,
    ) -> Result<()> {
        self.publication_checkpoint()?;
        let Some(v) = self.own_current(k) else {
            return Ok(());
        };
        let mut proposal = None;
        let group = match k {
            VoteKind::Enter => self.d().entry.map(|r| self.group(r)),
            VoteKind::Prevote => {
                if let Some(s) = self.d().slot {
                    if v.content.id == Some(self.proposal(s).header.content.id) {
                        proposal = Some(self.proposal(s));
                    }
                }
                Some(Group {
                    kind: CertKind::Row {
                        round: self.d().round,
                        kind: VoteKind::Prevote,
                    },
                    votes: Votes::Rows(&self.pv),
                })
            }
            VoteKind::Precommit => {
                if v.content.id.is_some() {
                    if let (Some(s), Some(vc)) = (self.d().slot, self.d().vc) {
                        if v.content.id == Some(self.proposal(s).header.content.id)
                            && self.d().valid_round == Some(self.d().round)
                        {
                            proposal = Some(self.proposal(s));
                            Some(self.group(vc.certificate))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    Some(Group {
                        kind: CertKind::Row {
                            round: self.d().round,
                            kind: VoteKind::Prevote,
                        },
                        votes: Votes::Rows(&self.pv),
                    })
                }
            }
        };
        let groups = group;
        observe::signed_vote("Publish", v);
        sink.send(
            target,
            Frame {
                message: Message::Ordinary,
                outer: Some(v),
                proposal,
                groups: groups.as_slice(),
            },
        );
        Ok(())
    }
    fn emit_proposal(&mut self, target: Target, sink: &mut impl Sink) -> Result<()> {
        if self.emission == Emission::Guided {
            return Ok(());
        }
        if self.c().proposer(self.d().height, self.d().round) != self.me {
            return Ok(());
        }
        let Some(s) = self.d().slot else {
            return Ok(());
        };
        self.publication_checkpoint()?;
        let p = self.proposal(s);
        if p.header.content.signer as usize != self.me {
            return Ok(());
        }
        let group = self
            .d()
            .vc
            .filter(|vc| self.proposal(vc.proposal).header.content.id == p.header.content.id)
            .map(|vc| self.group(vc.certificate));
        let groups = group;
        sink.send(
            target,
            Frame {
                message: Message::Ordinary,
                outer: None,
                proposal: Some(p),
                groups: groups.as_slice(),
            },
        );
        Ok(())
    }
    fn stage_selected(&mut self, kind: CertKind, source: Selection<'_>) -> Result<RegionRef> {
        let index = self.region_free()?;
        let n = self.c().members.len();
        let mut count = 0;
        let mut hash = region_hasher(kind);
        for signer in 0..n {
            let vote = match source {
                Selection::Pv(id) => self.pv[signer].clone().filter(|v| v.content.id == id),
                Selection::Pc(id) => {
                    self.pc[signer].clone().filter(|v| id.is_none_or(|id| v.content.id == id))
                }
                Selection::Frame(frame) => {
                    self.selected[signer].and_then(|i| self.accepted_vote(frame, i).cloned())
                }
                Selection::Group(g) => g
                    .votes
                    .iter()
                    .find(|v| v.content.signer as usize == signer)
                    .cloned(),
                Selection::Timeout(frame) => self.timeout_vote(frame, signer),
            };
            self.store.write_region_row(index, signer, vote.clone())?;
            if let Some(v) = vote {
                count += 1;
                hash_vote(&mut hash, &v);
            }
        }
        let digest = *hash.finalize().as_bytes();
        self.store.write_region_header(
            index,
            RegionHeader {
                kind,
                count,
                digest,
            },
        )?;
        Ok(RegionRef { index, digest })
    }
    fn start(
        &mut self,
        round: Round,
        entry: Option<RegionRef>,
        height_start: bool,
        sink: &mut impl Sink,
    ) -> Result<()> {
        self.c().check_round(round)?;
        let prior = self.before_entry();
        let mut d = self.d().clone();
        d.round = round;
        d.step = Step::Propose;
        d.entry = entry;
        d.intents = [None; 3];
        if self.me != usize::MAX {
            d.intents[0] = Some(VoteContent {
                height: d.height,
                round,
                kind: VoteKind::Enter,
                id: None,
                signer: self.me as u32,
            });
        }
        d.proposal_intent = None;
        d.proposal_published = false;
        d.height_remaining = 0;
        d.timers = [Timer::off(d.height, round); 4];
        d.timers[0] = Timer {
            active: true,
            remaining: self.c().timeouts.at(0, round)?,
            height: d.height,
            round,
        };
        if !height_start {
            d.slot = None;
            d.justified = false;
        }
        self.commit(d)?;
        if !height_start {
            self.clear_volatile();
        } else {
            self.replied.fill(false);
            self.acquiring = false;
        }
        self.materialize(VoteKind::Enter, sink)?;
        self.emit_vote(VoteKind::Enter, Target::All, sink)?;
        self.observe_entry(prior);
        if self.d().vc.is_none() {
            self.request_proposal(sink)?;
        }
        Ok(())
    }
    /// Whether this node proposes in this round and has yet to choose a value.
    fn proposing(&self) -> bool {
        self.d().step == Step::Propose
            && self.d().proposal_intent.is_none()
            && self.own_current(VoteKind::Prevote).is_none()
            && self.c().proposer(self.d().height, self.d().round) == self.me
    }
    /// Whether this node holds a valid value and its host would vote for it at
    /// this moment (`Sink::votes_for`).
    fn offers_valid_value(&self, sink: &mut impl Sink) -> bool {
        self.d().vc.is_some_and(|vc| {
            let approved = sink.votes_for(self.proposal(vc.proposal));
            self.observe_offer(vc.proposal, approved);
            approved
        })
    }
    fn request_proposal(&mut self, sink: &mut impl Sink) -> Result<()> {
        if self.proposing() && !self.acquiring {
            self.publication_checkpoint()?;
            self.acquiring = true;
            sink.acquire(ProposalTag {
                height: self.d().height,
                round: self.d().round,
            });
        }
        Ok(())
    }
    pub fn proposal_tag(&self) -> Option<ProposalTag> {
        self.store
            .descriptor()
            .filter(|d| {
                self.active
                    && d.step == Step::Propose
                    && self.c().proposer(d.height, d.round) == self.me
                    && d.proposal_intent.is_none()
            })
            .map(|d| ProposalTag {
                height: d.height,
                round: d.round,
            })
    }
    pub fn supply_proposal(
        &mut self,
        tag: ProposalTag,
        body: &[u8],
        status: Status,
        sink: &mut impl Sink,
    ) -> Result<()> {
        let r = self.supply_inner(tag, body, status, sink);
        self.finish(r)
    }
    fn supply_inner(
        &mut self,
        tag: ProposalTag,
        body: &[u8],
        status: Status,
        sink: &mut impl Sink,
    ) -> Result<()> {
        self.check()?;
        if self.proposal_tag() != Some(tag) || self.own_current(VoteKind::Prevote).is_some() {
            return Err(Error::Stale);
        }
        if status != Status::Valid {
            return Ok(());
        }
        if body.len() > self.c().max_body {
            return Err(Error::Invalid);
        }
        let fresh = (!self.offers_valid_value(sink)).then_some(body);
        self.propose(fresh, sink)
    }
    /// Propose `fresh`, or the valid value again where there is none. The intent
    /// written here settles the round: `complete_proposal` makes it durable before
    /// it signs, and a restart completes it without asking the host again.
    fn propose(&mut self, fresh: Option<&[u8]>, sink: &mut impl Sink) -> Result<()> {
        let slot = self.slot_free(BodyAllocation::Candidate)?;
        let (id, vr) = if let Some(body) = fresh {
            self.store.write_body(slot, body)?;
            self.observe_retention("Write", Some(slot));
            (self.c().body_id(body), None)
        } else {
            let vc = self.d().vc.ok_or(Error::Corrupt)?;
            self.store.copy_body(vc.proposal.index, slot)?;
            self.observe_retention("Copy", Some(slot));
            (
                self.proposal(vc.proposal).header.content.id,
                self.d().valid_round,
            )
        };
        let content = ProposalContent {
            height: self.d().height,
            round: self.d().round,
            valid_round: vr,
            id,
            signer: self.me as u32,
        };
        let mut d = self.d().clone();
        d.proposal_intent = Some(ProposalIntent { content, slot });
        self.commit(d)?;
        self.complete_proposal(sink)?;
        self.emit_proposal(Target::All, sink)?;
        self.drive(sink)
    }
    fn complete_proposal(&mut self, sink: &impl Sink) -> Result<()> {
        let Some(intent) = self.d().proposal_intent else {
            return Ok(());
        };
        if self.d().proposal_published {
            return Ok(());
        }
        let content = intent.content;
        if content.height != self.d().height || content.round != self.d().round {
            return Err(Error::Corrupt);
        }
        if self.d().slot.is_some_and(|s| {
            self.store
                .header(s.index)
                .is_some_and(|h| h.content == content)
        }) {
            return Ok(());
        }
        if self.c().body_id(self.store.body(intent.slot)) != content.id {
            return Err(Error::Corrupt);
        }
        let header = match self.store.own_header() {
            Some(h) if h.content == content => h.clone(),
            Some(h) if h.content.height == content.height && h.content.round == content.round => {
                return Err(Error::Corrupt);
            }
            _ => {
                // The body and proposal intent must be durable before signing.
                self.checkpoint()?;
                let h = match sink.with_signing_permit(None, || {
                    let header = Header::try_sign(self.c(), &self.key, content)?;
                    network_trace::finality::feedback(|| format!(
                        "SignedProposal {} {} {} {} {}",
                        network_trace::choice::value(Some(self.c().hash())),
                        header.content.height.0,
                        header.content.round,
                        header.content.signer,
                        network_trace::choice::value(Some(header.content.id)),
                    ));
                    Ok(header)
                }) {
                    // A pause can overtake validation or recovery. Keep the durable
                    // intent reserved and let this round time out normally.
                    Err(Error::Stale) => return Ok(()),
                    result => result?,
                };
                self.store.write_own_header(h.clone())?;
                h
            }
        };
        if let Some(vr) = content.valid_round {
            let Some(vc) = self.d().vc else {
                return Err(Error::Corrupt);
            };
            if self.group(vc.certificate).kind
                != (CertKind::Polka {
                    round: vr,
                    id: content.id,
                })
            {
                return Err(Error::Corrupt);
            }
        }
        let mut d = self.d().clone();
        d.slot = Some(SlotRef {
            index: intent.slot,
            header: header.identity(self.c()),
        });
        d.statuses[intent.slot] = Status::Valid;
        d.body_generations[intent.slot] = d.next_generation;
        d.next_generation = d.next_generation.checked_add(1).ok_or(Error::Exhausted)?;
        d.justified = content.valid_round.is_some();
        d.proposal_published = true;
        self.commit_with_header(d, Some(header.clone()))?;
        // Guided emission is a no-op, but retained headers can be attested by
        // the transport and body tags can escape through host validation.
        self.publication_checkpoint()?;
        self.observe_proposed(header.content, intent.slot);
        self.acquiring = false;
        Ok(())
    }
}
#[derive(Clone, Copy)]
enum Selection<'a> {
    Pv(Option<Id>),
    Pc(Option<Option<Id>>),
    Frame(Frame<'a>),
    Group(Group<'a>),
    Timeout(Frame<'a>),
}
fn region_hasher(kind: CertKind) -> blake3::Hasher {
    let mut h = blake3::Hasher::new();
    h.update(b"BFT/region/v1");
    match kind {
        CertKind::Polka { round, id } => {
            h.update(&[0]);
            h.update(&round.to_le_bytes());
            h.update(&id);
        }
        CertKind::Decision { round, id } => {
            h.update(&[1]);
            h.update(&round.to_le_bytes());
            h.update(&id);
        }
        CertKind::Timeout { round } => {
            h.update(&[2]);
            h.update(&round.to_le_bytes());
        }
        CertKind::Jump { round } => {
            h.update(&[3]);
            h.update(&round.to_le_bytes());
        }
        CertKind::Row { round, kind } => {
            h.update(&[4, kind as u8]);
            h.update(&round.to_le_bytes());
        }
    }
    h
}
fn hash_vote(h: &mut blake3::Hasher, v: &Vote) {
    h.update(&v.content.height.0.to_le_bytes());
    h.update(&v.content.round.to_le_bytes());
    h.update(&[v.content.kind as u8, v.content.id.is_some() as u8]);
    h.update(&v.content.signer.to_le_bytes());
    if let Some(id) = v.content.id {
        h.update(&id);
    }
    h.update(v.signature.as_bytes());
    if let Some(cosig) = &v.cosig {
        h.update(&cosig.key_version.to_le_bytes());
        h.update(cosig.signature.as_bytes());
    }
}
/// The roster position these keys sign at: their identity's, if they hold the key that entry
/// names. A node without that key observes, and says so.
fn local_member(c: &Config, key: &HotKeys) -> usize {
    match c.members.iter().position(|m| key.signs_as(m)) {
        Some(me) => me,
        None => {
            if let Some(member) = c.members.iter().find(|m| m.identity == key.identity()) {
                key.warn_unheld(member);
            }
            usize::MAX
        }
    }
}

pub mod atomic;
#[cfg(feature = "bench")]
pub mod bench;
pub mod chain;
pub mod durable;
pub mod evidence;
pub mod gossip;
pub mod keys;
pub mod merkle;
pub mod runtime;
pub mod validator;
pub mod wire;
pub use atomic::AtomicBlockStore;
mod checked_body;
mod core;
mod metrics;
mod observe;
mod recovery;
#[cfg(test)]
mod tests;
