// Template, NOT compiled directly. Run machine_arithmetic.py to insert source.
#![allow(dead_code, unused_variables)]
use std::convert::{TryFrom, TryInto};
pub type Id = [u8; 32];
pub type Round = u64;
#[derive(Clone, Debug, PartialEq, Eq)]
/* EXTRACT:MEMBER */
#[derive(Clone, Copy)]
/* EXTRACT:TIMEOUTS */
impl Timeouts {
/* EXTRACT:TIMEOUT_AT */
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
/* EXTRACT:CONFIG_METHODS */
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/* EXTRACT:VOTE_KIND */
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/* EXTRACT:VOTE_CONTENT */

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
/* EXTRACT:CHAIN_SERIALIZE */
/* EXTRACT:CHAIN_DESERIALIZE */
}
mod chain {
    use super::*;
    /* EXTRACT:MAX_ROUND */
/* EXTRACT:CHAIN_VOTE_BYTES */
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
    /* EXTRACT:CERT_KIND */
    #[derive(Clone, Copy)]
    /* EXTRACT:VOTES */
    /* EXTRACT:VOTES_IMPL */
    #[derive(Clone, Copy)]
    /* EXTRACT:GROUP */
    struct Durable { height: u64 }
    pub struct Engine { pub config: Config }
    impl Engine {
        fn c(&self) -> &Config { &self.config }
        fn d(&self) -> Durable { Durable { height: 1 } }
        /* EXTRACT:GROUP_VALID */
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
        Ok(/* EXTRACT:ROUND_INCREMENT */)
    }
    struct Generation { next_generation: u64 }
    fn bump_generation(d: &mut Generation) -> Result<()> {
        /* EXTRACT:GENERATION_INCREMENT */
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
