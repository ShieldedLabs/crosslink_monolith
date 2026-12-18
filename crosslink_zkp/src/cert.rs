//! What a finalizer signs, what a quorum certificate holds, and what a certificate commits to.
//!
//! Seat `j` signs `m_j = h2(T, pk_j)`, where `T` is the field digest of a namespace and the 44-byte
//! identity of the decision (value id, BFT height, round). A certificate lists `(roster index,
//! signature)` entries in increasing index order, with no public keys. Its commitment is
//! `C = h2(h2(T, bitmap), R)`: `bitmap` has one bit a seat that signed, and `R` is the Merkle root
//! over the seats, a signed seat's leaf being its signature's hash and any other leaf zero. A
//! certificate stored without its signatures keeps the round, `bitmap` and `R`, which is enough to
//! recompute `C`. The certificate tree's leaf is `h2(C, rc)`, `rc` the roster's commitment.

use ff::Field;

use crate::hash::{f_from_hash, f_to_bytes, h2, Bytes32, Rd, F};
use crate::lms::{self, Signature};

/// Seats in the toy chain's roster. The proof takes any count; the node will use 12.
pub const ROSTER: usize = 4;
pub const ROSTER_TAG: u64 = 0x524F53;
pub const NAMESPACE: &[u8; 32] = b"toy-crosslink-tfc-precommit-v1\0\0";
pub const IDENTITY_BYTES: usize = 44;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reject {
    Decode,
    BadLink,
    BadPow,
    NullAfterPointer,
    PointerRegresses,
    RepeatDiffers,
    UnknownTfc,
    TfcOutOfOrder,
    BadParent,
    UnknownSnapshot,
    SnapshotRegresses,
    BadCertificate,
    NotMinimal,
    NoCertificate,
    BadProof,
    BadRange,
    BelowFinality,
    NotLonger,
}

pub fn roster_commitment(pks: &[F], stakes: &[u64]) -> F {
    assert_eq!(pks.len(), stakes.len());
    let mut acc = F::from(ROSTER_TAG);
    for j in 0..pks.len() {
        acc = h2(acc, pks[j]);
        acc = h2(acc, F::from(stakes[j]));
    }
    acc
}

/// The finalizers that vote at one BFT height, by stake, padded with empty seats.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Roster {
    pub pks: [F; ROSTER],
    pub stakes: [u64; ROSTER],
}

impl Roster {
    pub fn from_stakes(table: &[(F, u64)]) -> Self {
        let mut members: Vec<(u64, Bytes32, F)> =
            table.iter().filter(|(_, s)| *s > 0).map(|(k, s)| (*s, f_to_bytes(k), *k)).collect();
        members.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
        let mut roster = Roster { pks: [F::ZERO; ROSTER], stakes: [0; ROSTER] };
        for (j, (stake, _, key)) in members.into_iter().take(ROSTER).enumerate() {
            roster.pks[j] = key;
            roster.stakes[j] = stake;
        }
        roster
    }

    pub fn commitment(&self) -> F {
        roster_commitment(&self.pks, &self.stakes)
    }

    pub fn total(&self) -> u128 {
        self.stakes.iter().map(|s| *s as u128).sum()
    }

    pub fn is_quorum(&self, signed: u128) -> bool {
        3 * signed > 2 * self.total()
    }

    pub fn stake_of(&self, bitmap: u16) -> u128 {
        (0..ROSTER).filter(|j| bitmap >> j & 1 == 1).map(|j| self.stakes[j] as u128).sum()
    }
}

/// The decision a precommit is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity {
    pub id: Bytes32,
    pub bft_height: u64,
    pub round: u32,
}

impl Identity {
    pub fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.id);
        out.extend_from_slice(&self.bft_height.to_le_bytes());
        out.extend_from_slice(&self.round.to_le_bytes());
    }

    pub fn decode(rd: &mut Rd) -> Option<Self> {
        Some(Identity { id: rd.bytes32()?, bft_height: rd.u64()?, round: rd.u32()? })
    }

    /// `T`, the field digest of the namespace and the identity.
    pub fn digest(&self) -> F {
        let mut bytes = Vec::with_capacity(IDENTITY_BYTES);
        self.encode(&mut bytes);
        f_from_hash(NAMESPACE, &bytes)
    }
}

/// What seat `j` signs.
pub fn seat_message(t: F, pk: F) -> F {
    h2(t, pk)
}

pub fn commitment_of(t: F, bitmap: u16, r: F) -> F {
    h2(h2(t, F::from(bitmap as u64)), r)
}

pub fn tree_leaf(c: F, rc: F) -> F {
    h2(c, rc)
}

/// The seat leaves of `seats` seats, padded with zero to a power of two. Entries past `seats` are
/// left out; the validity check refuses them.
pub fn seat_leaves(seats: usize, entries: &[(u16, Signature)]) -> Vec<F> {
    let mut leaves = vec![F::ZERO; seats.next_power_of_two()];
    for (j, sig) in entries {
        if (*j as usize) < seats {
            leaves[*j as usize] = sig.hash();
        }
    }
    leaves
}

pub fn seat_root(leaves: &[F]) -> F {
    let mut level = leaves.to_vec();
    while level.len() > 1 {
        level = level.chunks(2).map(|pair| h2(pair[0], pair[1])).collect();
    }
    level[0]
}

/// The siblings of seat `j`, bottom first.
pub fn seat_path(leaves: &[F], j: usize) -> Vec<F> {
    let mut path = Vec::new();
    let mut level = leaves.to_vec();
    let mut idx = j;
    while level.len() > 1 {
        path.push(level[idx ^ 1]);
        level = level.chunks(2).map(|pair| h2(pair[0], pair[1])).collect();
        idx >>= 1;
    }
    path
}

pub fn seat_path_root(leaf: F, j: usize, path: &[F]) -> F {
    let mut cur = leaf;
    for (l, sib) in path.iter().enumerate() {
        cur = if (j >> l) & 1 == 1 { h2(*sib, cur) } else { h2(cur, *sib) };
    }
    cur
}

pub fn bitmap_of(entries: &[(u16, Signature)]) -> u16 {
    entries.iter().fold(0, |bits, (j, _)| bits | 1u16.checked_shl(*j as u32).unwrap_or(0))
}

/// A quorum certificate, with its signatures or with only what commits to them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cert {
    Full { round: u32, entries: Vec<(u16, Signature)> },
    Stripped { round: u32, bitmap: u16, r: F },
}

impl Cert {
    pub fn round(&self) -> u32 {
        match self {
            Cert::Full { round, .. } | Cert::Stripped { round, .. } => *round,
        }
    }

    pub fn bitmap(&self) -> u16 {
        match self {
            Cert::Full { entries, .. } => bitmap_of(entries),
            Cert::Stripped { bitmap, .. } => *bitmap,
        }
    }

    pub fn r(&self) -> F {
        match self {
            Cert::Full { entries, .. } => seat_root(&seat_leaves(ROSTER, entries)),
            Cert::Stripped { r, .. } => *r,
        }
    }

    pub fn is_full(&self) -> bool {
        matches!(self, Cert::Full { .. })
    }

    pub fn commitment(&self, t: F) -> F {
        commitment_of(t, self.bitmap(), self.r())
    }

    pub fn stripped(&self) -> Cert {
        Cert::Stripped { round: self.round(), bitmap: self.bitmap(), r: self.r() }
    }

    pub fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Cert::Full { round, entries } => {
                out.push(1);
                out.extend_from_slice(&round.to_le_bytes());
                out.push(entries.len() as u8);
                for (j, sig) in entries {
                    out.extend_from_slice(&j.to_le_bytes());
                    sig.encode(out);
                }
            }
            Cert::Stripped { round, bitmap, r } => {
                out.push(2);
                out.extend_from_slice(&round.to_le_bytes());
                out.extend_from_slice(&bitmap.to_le_bytes());
                out.extend_from_slice(&f_to_bytes(r));
            }
        }
    }

    pub fn decode(rd: &mut Rd) -> Option<Self> {
        match rd.u8()? {
            1 => {
                let round = rd.u32()?;
                let n = rd.u8()? as usize;
                if n > ROSTER {
                    return None;
                }
                let mut entries = Vec::with_capacity(n);
                for _ in 0..n {
                    entries.push((rd.u16()?, Signature::decode(rd)?));
                }
                Some(Cert::Full { round, entries })
            }
            2 => Some(Cert::Stripped { round: rd.u32()?, bitmap: rd.u16()?, r: rd.f()? }),
            _ => None,
        }
    }
}

/// The checks that need no signature: every seat named holds stake, the named seats are a quorum,
/// and the certificate is minimal, every signer needed for the quorum.
pub fn bitmap_ok(roster: &Roster, bitmap: u16) -> Result<(), Reject> {
    if bitmap >> ROSTER != 0 {
        return Err(Reject::BadCertificate);
    }
    let signed = roster.stake_of(bitmap);
    for j in 0..ROSTER {
        if bitmap >> j & 1 == 1 && roster.stakes[j] == 0 {
            return Err(Reject::BadCertificate);
        }
    }
    if !roster.is_quorum(signed) {
        return Err(Reject::BadCertificate);
    }
    for j in 0..ROSTER {
        if bitmap >> j & 1 == 1 && roster.is_quorum(signed - roster.stakes[j] as u128) {
            return Err(Reject::NotMinimal);
        }
    }
    Ok(())
}

/// The whole check of a certificate under `roster` for the decision `t`.
pub fn cert_ok(roster: &Roster, t: F, cert: &Cert) -> Result<(), Reject> {
    if let Cert::Full { entries, .. } = cert {
        let mut next = 0usize;
        for (j, sig) in entries {
            let j = *j as usize;
            if j < next || j >= ROSTER {
                return Err(Reject::BadCertificate);
            }
            if !lms::verify(&roster.pks[j], &seat_message(t, roster.pks[j]), sig) {
                return Err(Reject::BadCertificate);
            }
            next = j + 1;
        }
    }
    bitmap_ok(roster, cert.bitmap())
}

/// Seats that two certificates both count.
pub fn overlap(a: u16, b: u16) -> Vec<usize> {
    (0..ROSTER).filter(|j| (a & b) >> j & 1 == 1).collect()
}

/// One side of equivocation evidence: a signature and its path to the certificate's `R`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvidenceSide {
    pub identity: Identity,
    pub bitmap: u16,
    pub sig: Signature,
    pub path: Vec<F>,
}

/// Evidence that seat `seat` signed two decisions at one BFT height and round.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evidence {
    pub seat: u16,
    pub sides: [EvidenceSide; 2],
}

/// Evidence from two full certificates, if both count `seat` for different decisions at one
/// height and round.
pub fn make_evidence(seat: usize, a: (&Identity, &Cert), b: (&Identity, &Cert)) -> Option<Evidence> {
    let side = |(identity, cert): (&Identity, &Cert)| -> Option<EvidenceSide> {
        let Cert::Full { entries, .. } = cert else { return None };
        let sig = entries.iter().find(|(j, _)| *j as usize == seat)?.1.clone();
        let leaves = seat_leaves(ROSTER, entries);
        Some(EvidenceSide { identity: *identity, bitmap: bitmap_of(entries), sig, path: seat_path(&leaves, seat) })
    };
    let ev = Evidence { seat: seat as u16, sides: [side(a)?, side(b)?] };
    let [x, y] = &ev.sides;
    let conflict = x.identity.bft_height == y.identity.bft_height && x.identity.round == y.identity.round && x.identity.id != y.identity.id;
    conflict.then_some(ev)
}

/// Checks evidence against the two certificates' commitments and the seat's key alone.
pub fn verify_evidence(ev: &Evidence, pk: &F, commitments: [F; 2]) -> bool {
    let [x, y] = &ev.sides;
    if x.identity.bft_height != y.identity.bft_height || x.identity.round != y.identity.round || x.identity.id == y.identity.id {
        return false;
    }
    let seat = ev.seat as usize;
    if seat >= ROSTER {
        return false;
    }
    let depth = ROSTER.next_power_of_two().trailing_zeros() as usize;
    ev.sides.iter().zip(commitments).all(|(side, c)| {
        let t = side.identity.digest();
        side.bitmap >> seat & 1 == 1
            && side.path.len() == depth
            && lms::verify(pk, &seat_message(t, *pk), &side.sig)
            && commitment_of(t, side.bitmap, seat_path_root(side.sig.hash(), seat, &side.path)) == c
    })
}
