// Template, NOT compiled directly. Run machine_arithmetic.py to insert source.
#![allow(dead_code, unused_variables)]
use std::convert::{TryFrom, TryInto};
pub type Id = [u8; 32];
pub type Round = u64;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub public_key: [u8; 32],
    pub weight: u64,
}
#[derive(Clone, Copy)]
pub struct Timeouts {
    pub propose: u64,
    pub prevote: u64,
    pub precommit: u64,
    pub inc_propose: u64,
    pub inc_prevote: u64,
    pub inc_precommit: u64,
}
impl Timeouts {
fn at(self, kind: usize, r: Round) -> Result<u64> {
        let (base, inc) = match kind {
            0 => (self.propose, self.inc_propose),
            1 | 2 => (self.prevote, self.inc_prevote),
            _ => (self.precommit, self.inc_precommit),
        };
        base.checked_add(inc.checked_mul(r).ok_or(Error::Exhausted)?)
            .ok_or(Error::Exhausted)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Error { Config, Invalid, Exhausted }
type Result<T> = std::result::Result<T, Error>;

// Crypto verification is overapproximated: every public key is allowed.
// This can admit additional configurations; it cannot hide arithmetic overflow.
struct VerificationKey;
struct VerificationKeyBytes([u8; 32]);
impl From<[u8; 32]> for VerificationKeyBytes {
    fn from(v: [u8; 32]) -> Self { Self(v) }
}
impl TryFrom<VerificationKeyBytes> for VerificationKey {
    type Error = ();
    fn try_from(_: VerificationKeyBytes) -> std::result::Result<Self, ()> { Ok(Self) }
}
struct Config { members: Vec<Member>, total: u64, crosslink: bool }
impl Config {
pub fn quorum(&self, w: u64) -> bool {
        w <= self.total && 3 * w > 2 * self.total
    }
pub fn witness(&self, w: u64) -> bool {
        w <= self.total && 3 * w > self.total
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
                || members[..i].iter().any(|x| x.public_key == m.public_key)
                || VerificationKey::try_from(VerificationKeyBytes::from(m.public_key)).is_err()
            {
                return Err(Error::Config);
            }
            total = total.checked_add(m.weight).ok_or(Error::Config)?;
        }
        total.checked_mul(3).ok_or(Error::Config)?;
        Ok(Self { members, total, crosslink })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoteKind {
    Enter,
    Prevote,
    Precommit,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoteContent {
    pub height: u64,
    pub round: Round,
    pub kind: VoteKind,
    pub id: Option<Id>,
    pub signer: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PubKeyID([u8; 32]);
// dev renamed Blake3Hash to TFCHash and wrapped the vote height in BftHeight64.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TFCHash([u8; 32]);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BftHeight64(pub u64);
mod zcash_primitives { pub mod bft { pub use super::super::BftHeight64; } }
#[derive(Clone, Debug, PartialEq, Eq)]
struct Vote {
    validator_address: PubKeyID,
    value: TFCHash,
    height: BftHeight64,
    typ: bool,
    round: i32,
}
type ChainVote = Vote;
impl Vote {
pub fn to_bytes(&self) -> [u8; 76] {
        let mut buf = [0_u8; 76];
        buf[0..32].copy_from_slice(self.validator_address.0.as_ref());
        buf[32..64].copy_from_slice(&self.value.0);
        buf[64..72].copy_from_slice(&self.height.0.to_le_bytes());

        let mut merged_round_val: u32 = (self.round & 0x7fff_ffff) as u32;
        if self.typ {
            merged_round_val |= 0x8000_0000;
        }
        buf[72..76].copy_from_slice(&merged_round_val.to_le_bytes());
        buf
    }
pub fn from_bytes(bytes: &[u8; 76]) -> Vote {
        let value_hash_bytes = bytes[32..64].try_into().unwrap();
        let height = BftHeight64(u64::from_le_bytes(bytes[64..72].try_into().unwrap()));

        let merged_round_val = u32::from_le_bytes(bytes[72..76].try_into().unwrap());

        let typ = merged_round_val & 0x8000_0000 != 0;
        let round = (merged_round_val & 0x7fff_ffff) as i32;

        Vote {
            validator_address: PubKeyID(bytes[0..32].try_into().unwrap()),
            value: TFCHash(value_hash_bytes),
            height,
            typ,
            round,
        }
    }
}
mod chain {
    use super::*;
    pub const MAX_ROUND: Round = 0x7fff_ffff;
pub(super) fn vote_bytes(config: &Config, content: VoteContent) -> Result<[u8; 76]> {
    config.check_round(content.round)?;
    let round = i32::try_from(content.round).map_err(|_| Error::Exhausted)?;
    if content.kind == VoteKind::Enter || content.id == Some([0; 32]) {
        return Err(Error::Invalid);
    }
    let member = config
        .members
        .get(content.signer as usize)
        .ok_or(Error::Invalid)?;
    Ok(ChainVote {
        validator_address: PubKeyID(member.public_key),
        value: TFCHash(content.id.unwrap_or([0; 32])),
        height: zcash_primitives::bft::BftHeight64(content.height),
        typ: content.kind == VoteKind::Precommit,
        round,
    }
    .to_bytes())
}
}

// Actual certificate iteration + duplicate guard; only signature verification
// is overapproximated to accept every in-range member. verified_outer = None.
mod group_boundary {
    use super::*;
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Vote { pub content: VoteContent }
    impl Vote {
        fn verify(&self, c: &Config) -> bool { (self.content.signer as usize) < c.members.len() }
    }
    #[derive(Clone, Copy)]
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
    struct Durable { height: u64 }
    pub struct Engine { pub config: Config }
    impl Engine {
        fn c(&self) -> &Config { &self.config }
        fn d(&self) -> Durable { Durable { height: 1 } }
        fn group_valid_with_outer(&self, g: Group<'_>, verified_outer: Option<&Vote>) -> bool {
        let n = self.c().members.len();
        if g.votes.is_empty() || g.votes.len() > n {
            return false;
        }
        let mut weight = 0;
        for (i, v) in g.votes.iter().enumerate() {
            let c = v.content;
            if c.height != self.d().height
                || !(verified_outer == Some(v) || v.verify(self.c()))
                || g.votes.iter().take(i).any(|x| x.content.signer == c.signer)
            {
                return false;
            }
            let matches = match g.kind {
                CertKind::Polka { round, id } => {
                    c.kind == VoteKind::Prevote && c.round == round && c.id == Some(id)
                }
                CertKind::Decision { round, id } => {
                    c.kind == VoteKind::Precommit && c.round == round && c.id == Some(id)
                }
                CertKind::Timeout { round } => c.kind == VoteKind::Precommit && c.round == round,
                CertKind::Jump { round } => c.round >= round,
                CertKind::Row { round, kind } => {
                    kind != VoteKind::Enter && c.round == round && c.kind == kind
                }
            };
            if !matches {
                return false;
            }
            weight += self.c().members[c.signer as usize].weight;
        }
        match g.kind {
            CertKind::Polka { .. } | CertKind::Decision { .. } | CertKind::Timeout { .. } => {
                self.c().quorum(weight)
            }
            CertKind::Jump { .. } => self.c().witness(weight),
            CertKind::Row { .. } => true,
        }
    }
        pub fn check(&self, votes: Votes<'_>) -> bool {
            self.group_valid_with_outer(Group {
                kind: CertKind::Row { round: 0, kind: VoteKind::Prevote }, votes
            }, None)
        }
    }
}

fn config(total: u64, crosslink: bool) -> Config {
    Config { members: vec![Member { public_key: [7; 32], weight: total }], total, crosslink }
}
fn valid_timeouts() -> Timeouts {
    Timeouts { propose: 0, prevote: 0, precommit: 0,
               inc_propose: 3, inc_prevote: 1, inc_precommit: 2 }
}

// Full-width inputs, NOT a finite table of selected values. Overflow checks on.
#[kani::proof]
fn quorum_and_witness_all_u64() {
    let total: u64 = kani::any();
    let w: u64 = kani::any();
    kani::assume(total.checked_mul(3).is_some());
    let c = config(total, false);
    assert_eq!(c.quorum(w), w <= total && 3u128 * w as u128 > 2u128 * total as u128);
    assert_eq!(c.witness(w), w <= total && 3u128 * w as u128 > total as u128);
    if w > total {
        assert!(!c.quorum(w));
        assert!(!c.witness(w));
    }
}

// The actual constructor prefix, with all original guards, on FOUR members.
// Crypto is permissive; key distinctness and positivity remain actual Rust.
#[kani::proof]
#[kani::unwind(6)]
fn constructor_four_members_all_u64() {
    let weights: [u64; 4] = kani::any();
    let mut members = Vec::new();
    for i in 0..4 {
        let mut key = [0; 32];
        key[0] = i as u8;
        members.push(Member { public_key: key, weight: weights[i] });
    }
    let result = Config::build([0; 32], members, 1, 1, valid_timeouts(), false);
    let wide = weights.iter().map(|w| *w as u128).sum::<u128>();
    let acceptable = weights.iter().all(|w| *w > 0) && wide * 3 <= u64::MAX as u128;
    assert_eq!(result.is_ok(), acceptable);
    if let Ok(c) = result {
        assert_eq!(c.total as u128, wide);
        assert!(c.total <= u64::MAX / 3);
    }
}

// All-width inductive arithmetic obligation, NOT the engine's membership proof.
// Given unique-subset bookkeeping, an arbitrary next fresh weight cannot wrap.
#[kani::proof]
fn unique_subset_inductive_step_all_u64() {
    let total: u64 = kani::any();
    let accumulated: u64 = kani::any();
    let next: u64 = kani::any();
    kani::assume(total <= u64::MAX / 3);
    kani::assume(accumulated <= total);
    kani::assume(next <= total - accumulated);
    let mut weight = accumulated;
    weight += next;
    assert!(weight <= total);
    assert_eq!(weight as u128, accumulated as u128 + next as u128);
}

#[kani::proof]
fn round_guard_all_u64() {
    let round: u64 = kani::any();
    let crosslink: bool = kani::any();
    let c = config(1, crosslink);
    assert_eq!(c.check_round(round).is_ok(), !crosslink || round <= 0x7fff_ffff);
    if crosslink && c.check_round(round).is_ok() {
        assert!(i32::try_from(round).is_ok());
        assert!(round <= i32::MAX as u64);
    }
}

#[kani::proof]
#[kani::unwind(33)]
fn chain_codec_roundtrip_all_bits() {
    let r: u32 = kani::any();
    kani::assume(r <= 0x7fff_ffff);
    let v = Vote { validator_address: PubKeyID(kani::any()), value: TFCHash(kani::any()),
                   height: BftHeight64(kani::any()), typ: kani::any(), round: r as i32 };
    assert_eq!(Vote::from_bytes(&v.to_bytes()), v);
}

#[kani::proof]
#[kani::unwind(77)]
fn chain_round_kind_injective() {
    let a: u32 = kani::any();
    let b: u32 = kani::any();
    let ka: bool = kani::any();
    let kb: bool = kani::any();
    kani::assume(a <= 0x7fff_ffff && b <= 0x7fff_ffff);
    let va = Vote { validator_address: PubKeyID([0; 32]), value: TFCHash([0; 32]),
                    height: BftHeight64(0), typ: ka, round: a as i32 };
    let vb = Vote { round: b as i32, typ: kb, ..va.clone() };
    assert_eq!(va.to_bytes() == vb.to_bytes(), a == b && ka == kb);
}

#[kani::proof]
#[kani::unwind(33)]
fn chain_admitted_vote_exact_fields() {
    let round: u64 = kani::any();
    let height: u64 = kani::any();
    let is_pc: bool = kani::any();
    let id: Option<Id> = kani::any();
    let c = config(1, true);
    let v = VoteContent { height, round, kind: if is_pc { VoteKind::Precommit } else { VoteKind::Prevote },
                          id, signer: 0 };
    let result = chain::vote_bytes(&c, v);
    assert_eq!(result.is_ok(), round <= 0x7fff_ffff && id != Some([0; 32]));
    if let Ok(bytes) = result {
        let decoded = Vote::from_bytes(&bytes);
        assert_eq!(decoded.height.0, height);
        assert_eq!(decoded.round as u64, round);
        assert_eq!(decoded.typ, is_pc);
        assert_eq!(decoded.value.0, id.unwrap_or([0; 32]));
        assert_eq!(decoded.validator_address.0, [7; 32]);
    }
}

#[kani::proof]
#[kani::unwind(77)]
fn chain_nil_distinct_from_every_admitted_nonnil() {
    let id: Id = kani::any();
    let round: u64 = kani::any();
    let pc: bool = kani::any();
    kani::assume(id != [0; 32]);
    kani::assume(round <= 0x7fff_ffff);
    let c = config(1, true);
    let nil = VoteContent { height: 1, round, kind: if pc { VoteKind::Precommit } else { VoteKind::Prevote },
                            id: None, signer: 0 };
    let nonnil = VoteContent { id: Some(id), ..nil };
    assert_ne!(chain::vote_bytes(&c, nil).unwrap(), chain::vote_bytes(&c, nonnil).unwrap());
    assert!(!c.valid_id([0; 32]));
}

#[kani::proof]
fn checked_round_generation_step_all_u64() {
    // These are the exact checked_add(1) expressions used in production.
    // They prove the primitive boundary, not commit atomicity or storage effects.
    let current: u64 = kani::any();
    fn next_round(r: u64) -> Result<u64> {
        Ok(r.checked_add(1).ok_or(Error::Exhausted)?)
    }
    struct Generation { next_generation: u64 }
    fn bump_generation(d: &mut Generation) -> Result<()> {
        d.next_generation = d.next_generation.checked_add(1).ok_or(Error::Exhausted)?;
        Ok(())
    }
    let next = next_round(current);
    let mut d = Generation { next_generation: current };
    let generation = bump_generation(&mut d);
    assert_eq!(generation.is_err(), current == u64::MAX);
    if generation.is_ok() {
        assert_eq!(Some(d.next_generation), next.ok());
    } else {
        assert_eq!(d.next_generation, current);
    }
    assert_eq!(next.is_err(), current == u64::MAX);
    if let Ok(next) = next {
        assert!(next > current);
        assert_eq!(next as u128, current as u128 + 1);
    }
    let c = config(1, true);
    if current == chain::MAX_ROUND {
        assert!(c.check_round(next.unwrap()).is_err());
    }
}

#[kani::proof]
fn timeout_all_u64() {
    let base: u64 = kani::any();
    let inc: u64 = kani::any();
    let round: u64 = kani::any();
    let t = Timeouts { propose: base, prevote: base, precommit: base,
                       inc_propose: inc, inc_prevote: inc, inc_precommit: inc };
    let result = t.at(0, round);
    let wide = base as u128 + inc as u128 * round as u128;
    assert_eq!(result.is_ok(), wide <= u64::MAX as u128);
    if let Ok(value) = result { assert_eq!(value as u128, wide); }
}

#[kani::proof]
#[kani::unwind(6)]
fn group_duplicate_guard_no_weight_wrap_four_members() {
    let weights: [u64; 4] = kani::any();
    let signers: [u32; 4] = kani::any();
    let length: usize = kani::any();
    let rows: bool = kani::any();
    kani::assume(length >= 1 && length <= 4);
    let wide = weights.iter().map(|w| *w as u128).sum::<u128>();
    kani::assume(wide <= (u64::MAX / 3) as u128);
    for i in 0..4 {
        kani::assume(weights[i] > 0);
        kani::assume(signers[i] < 4); // membership premise, full duplicate space
    }
    let mut members = Vec::new();
    for i in 0..4 {
        let mut key = [0; 32];
        key[0] = i as u8;
        members.push(Member { public_key: key, weight: weights[i] });
    }
    let c = Config { members, total: wide as u64, crosslink: false };
    let votes = signers.map(|signer| group_boundary::Vote {
        content: VoteContent { height: 1, round: 0, kind: VoteKind::Prevote,
                               id: Some([1; 32]), signer }
    });
    let mut unique_and_valid = true;
    for i in 0..length {
        unique_and_valid &= signers[i] < 4;
        for j in 0..i { unique_and_valid &= signers[i] != signers[j]; }
    }
    let engine = group_boundary::Engine { config: c };
    let option_votes = votes.map(Some);
    let actual = if rows {
        engine.check(group_boundary::Votes::Rows(&option_votes[..length]))
    } else {
        engine.check(group_boundary::Votes::Dense(&votes[..length]))
    };
    assert_eq!(actual, unique_and_valid);
}

// Additional source-slice proofs. Included by machine_arithmetic.py, not alone.
// All round/identifier bits remain production-width; mocks carry explicit proof
// premises and do not claim crypto, row provenance, storage, or full refinement.
mod vote_guard_boundary {
    use super::*;
    use super::group_boundary::CertKind;
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Status {
    Valid,
    Invalid,
}
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Step {
    PreRound,
    Propose,
    Prevote,
    Precommit,
    Decided,
}
    #[derive(Clone, Copy)]
    struct Content { round: Round, valid_round: Option<Round>, id: Id }
    #[derive(Clone, Copy)]
    struct Header { content: Content }
    #[derive(Clone, Copy)]
    struct Proposal { header: Header }
    #[derive(Clone, Copy)]
    struct SlotRef { index: usize }
    #[derive(Clone, Copy)]
    struct Certified { proposal: SlotRef, certificate: CertKind }
    #[derive(Clone)]
    struct Descriptor {
        height: u64, round: Round, step: Step, slot: Option<SlotRef>,
        statuses: [Status; 1], justified: bool, locked_round: Option<Round>,
        locked_id: Option<Id>, valid_round: Option<Round>, vc: Option<Certified>,
        intents: [Option<VoteContent>; 3],
    }
    enum Selection { Pv(Option<Id>) }
    enum Target { All }
    trait Sink {}
    struct Noop;
    impl Sink for Noop {}
    struct Engine {
        config: Config, descriptor: Descriptor, header: Header,
        row_weight: u64, me: usize, emitted: Option<VoteContent>,
        // Volatile install-time host check in flight (#521); any value.
        asking: [u8; 1],
    }
    impl Engine {
        fn c(&self) -> &Config { &self.config }
        fn d(&self) -> &Descriptor { &self.descriptor }
        fn proposal(&self, _: SlotRef) -> Proposal { Proposal { header: self.header } }
        fn row_weight(&self, _: VoteKind, _: Option<Option<Id>>) -> u64 { self.row_weight }
        fn stage_selected(&mut self, k: CertKind, _: Selection) -> Result<CertKind> { Ok(k) }
        fn commit(&mut self, d: Descriptor) -> Result<()> { self.descriptor = d; Ok(()) }
        fn materialize(&mut self, k: VoteKind) -> Result<()> {
            self.emitted = self.descriptor.intents[k as usize];
            Ok(())
        }
        fn emit_vote(&mut self, _: VoteKind, _: Target, _: &mut impl Sink) -> Result<()> { Ok(()) }
        fn choice(&self) -> Option<Option<Id>> {
            let choice = self.d().slot.and_then(|s| {
                    let p = self.proposal(s).header.content;
                    if self.asking[s.index] != 0 {
                        // The host check this body's install started is in
                        // flight; its answer casts the vote (validity below).
                        return None;
                    }
                    match self.d().statuses[s.index] {
                        // "No", whatever the reason: prevote nil at once (lines
                        // 22/28), as the old engine does. Not final: the body is
                        // asked again and lines 36/49 use a later Valid.
                        Status::Invalid => Some(None),
                        Status::Valid => {
                            if p.valid_round.is_some() && !self.d().justified {
                                return None;
                            }
                            let allowed = if let Some(vr) = p.valid_round {
                                (self.d().locked_round.is_none_or(|lr| lr <= vr)
                                    || self.d().locked_id == Some(p.id))
                            } else {
                                self.d().locked_round.is_none() || self.d().locked_id == Some(p.id)
                            };
                            Some(allowed.then_some(p.id))
                        }
                    }
                });
            choice
        }
        fn apply_polka(&mut self, sink: &mut impl Sink) -> Result<()> {
            loop {
                let step = self.d().step;
                if matches!(step, Step::Prevote | Step::Precommit) {
                if let Some(s) = self.d().slot {
                    let id = self.proposal(s).header.content.id;
                    if self.d().statuses[s.index] == Status::Valid
                        && self
                            .c()
                            .quorum(self.row_weight(VoteKind::Prevote, Some(Some(id))))
                        && self.d().valid_round != Some(self.d().round)
                    {
                        let region = self.stage_selected(
                            CertKind::Polka {
                                round: self.d().round,
                                id,
                            },
                            Selection::Pv(Some(id)),
                        )?;
                        let mut d = self.d().clone();
                        d.vc = Some(Certified {
                            proposal: s,
                            certificate: region,
                        });
                        d.valid_round = Some(d.round);
                        if step == Step::Prevote {
                            d.locked_round = Some(d.round);
                            d.locked_id = Some(id);
                            d.step = Step::Precommit;
                            if self.me != usize::MAX {
                                d.intents[2] = Some(VoteContent {
                                    height: d.height,
                                    round: d.round,
                                    kind: VoteKind::Precommit,
                                    id: Some(id),
                                    signer: self.me as u32,
                                });
                            }
                        }
                        self.commit(d)?;
                        if step == Step::Prevote {
                            self.materialize(VoteKind::Precommit)?;
                            self.emit_vote(VoteKind::Precommit, Target::All, sink)?;
                        }
                        continue;
                    }
                }
            }
                return Ok(());
            }
        }
    }
    fn header_round_valid(p: Content) -> bool { p.valid_round.is_none_or(|r| r < p.round) }
    fn status() -> Status {
        if kani::any() { Status::Invalid } else { Status::Valid }
    }
    fn engine() -> Engine {
        let round: u64 = kani::any();
        let present: bool = kani::any();
        Engine {
            config: config(1, false),
            descriptor: Descriptor {
                height: 1, round, step: Step::Propose,
                slot: if present { Some(SlotRef { index: 0 }) } else { None },
                statuses: [status()], justified: kani::any(),
                locked_round: kani::any(), locked_id: kani::any(), valid_round: kani::any(),
                vc: None, intents: [None; 3],
            },
            header: Header { content: Content { round, valid_round: kani::any(), id: kani::any() } },
            row_weight: 0, me: 0, emitted: None, asking: [kani::any()],
        }
    }

    #[kani::proof]
    #[kani::unwind(33)]
    fn pv_choice_implies_kernel_may_pv_all_u64() {
        let e = engine();
        let p = e.header.content;
        let polka_at_valid_round: bool = kani::any();
        // Interface assumptions, NOT properties of the mocks:
        // 1. Accepted header's valid round is strictly older than its round.
        // 2. justified for a supplied valid-round claim implies genuine polka.
        kani::assume(header_round_valid(p));
        kani::assume(!(e.d().justified && p.valid_round.is_some()) || polka_at_valid_round);
        if let Some(Some(chosen)) = e.choice() {
            assert_eq!(chosen, p.id);
            assert!(e.d().slot.is_some());
            assert_eq!(e.d().statuses[0], Status::Valid);
            let witness = p.valid_round.filter(|_| polka_at_valid_round);
            let kernel_may_pv = e.d().locked_round.is_none()
                || e.d().locked_id == Some(chosen)
                || match (e.d().locked_round, witness) {
                    (Some(lr), Some(vr)) => lr <= vr && vr < e.d().round,
                    _ => false,
                };
            assert!(kernel_may_pv);
        }
    }

    // Assertion helper: compare all identifier bytes without a library memcmp
    // loop, so the actual control loop can use a tight, CHECKED unwind bound.
    fn same_id(a: Id, b: Id) -> bool {
        a[0] == b[0] && a[1] == b[1] && a[2] == b[2] && a[3] == b[3]
        && a[4] == b[4] && a[5] == b[5] && a[6] == b[6] && a[7] == b[7]
        && a[8] == b[8] && a[9] == b[9] && a[10] == b[10] && a[11] == b[11]
        && a[12] == b[12] && a[13] == b[13] && a[14] == b[14] && a[15] == b[15]
        && a[16] == b[16] && a[17] == b[17] && a[18] == b[18] && a[19] == b[19]
        && a[20] == b[20] && a[21] == b[21] && a[22] == b[22] && a[23] == b[23]
        && a[24] == b[24] && a[25] == b[25] && a[26] == b[26] && a[27] == b[27]
        && a[28] == b[28] && a[29] == b[29] && a[30] == b[30] && a[31] == b[31]
    }
    fn same_optional_id(a: Option<Id>, b: Option<Id>) -> bool {
        match (a, b) { (None, None) => true, (Some(a), Some(b)) => same_id(a, b), _ => false }
    }

    #[kani::proof]
    #[kani::unwind(3)]
    fn pc_emission_implies_current_polka_and_lock_all_u64() {
        let mut e = engine();
        let total: u64 = kani::any();
        kani::assume(total <= u64::MAX / 3);
        e.config.total = total;
        e.row_weight = kani::any();
        let selector: u8 = kani::any();
        kani::assume(selector < 5);
        e.descriptor.step = match selector {
            0 => Step::PreRound, 1 => Step::Propose, 2 => Step::Prevote,
            3 => Step::Precommit, _ => Step::Decided,
        };
        let observer: bool = kani::any();
        e.me = if observer { usize::MAX } else { 0 };
        let current_polka: bool = kani::any();
        // Authentic distinct matching PV rows with a quorum imply a polka.
        // row_weight itself is supplied, not recomputed/proved by this mock.
        kani::assume(!e.c().quorum(e.row_weight) || current_polka);
        let original_step = e.d().step;
        let original_lock_round = e.d().locked_round;
        let original_lock_id = e.d().locked_id;
        e.apply_polka(&mut Noop).unwrap();
        if let Some(v) = e.emitted {
            assert_eq!(original_step, Step::Prevote);
            assert!(!observer);
            assert_eq!(v.kind, VoteKind::Precommit);
            assert_eq!(v.round, e.d().round);
            assert!(same_optional_id(v.id, Some(e.header.content.id)));
            assert_eq!(e.d().statuses[0], Status::Valid);
            assert!(current_polka);
            assert_eq!(e.d().locked_round, Some(v.round));
            assert!(same_optional_id(e.d().locked_id, v.id));
            assert_eq!(e.d().valid_round, Some(v.round));
        }
        if original_step == Step::Precommit {
            assert!(e.emitted.is_none());
            assert_eq!(e.d().locked_round, original_lock_round);
            assert!(same_optional_id(e.d().locked_id, original_lock_id));
        }
    }
}
