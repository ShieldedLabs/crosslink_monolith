//! V5 public statements and private batches. Keep historical u32 artifacts
//! out of this API. All public lengths and integers have fixed little-endian
//! encodings. A roster row and a signer's BLINCS message both name the
//! finalizer, so two finalizers may hold the same hot key and stay apart.

use super::{derive, parent, Check, Context, Hash, Statement, MAX};
use bincode::Options;
use pq_blincs::{PK_BYTES, SIG_BYTES};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const STATEMENT: usize = 238;
pub const ROW: usize = PK_BYTES + 8 + 32;
pub const HINT: usize = 144;
pub const BATCH_LIMIT: usize = 214 + (MAX as usize) * (8 + ROW + 1 + 8 + SIG_BYTES);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Member {
    pub key: [u8; PK_BYTES],
    pub stake: u64,
    pub finalizer: [u8; 32],
}

impl Member {
    pub fn wire(self) -> [u8; ROW] {
        let mut row = [0; ROW];
        row[..PK_BYTES].copy_from_slice(&self.key);
        row[PK_BYTES..PK_BYTES + 8].copy_from_slice(&self.stake.to_le_bytes());
        row[PK_BYTES + 8..].copy_from_slice(&self.finalizer);
        row
    }

    pub fn parse(row: &[u8]) -> Check<Self> {
        let row: &[u8; ROW] = row.try_into().map_err(|_| "bad member length")?;
        Ok(Self {
            key: row[..PK_BYTES].try_into().unwrap(),
            stake: u64::from_le_bytes(row[PK_BYTES..PK_BYTES + 8].try_into().unwrap()),
            finalizer: row[PK_BYTES + 8..].try_into().unwrap(),
        })
    }
}

/// Preserve seat order and seat no finalizer twice. A second seat of one
/// finalizer would count its one signature twice. A repeated key is fine.
/// Zero digests extend the bottom level to the smallest enclosing power of
/// two only.
pub fn roster_digest(members: &[Member]) -> Check<Hash> {
    if !(1..=usize::from(MAX)).contains(&members.len()) {
        return Err("unsupported roster length");
    }
    let mut seen = BTreeSet::new();
    let mut level = Vec::with_capacity(members.len().next_power_of_two());
    for m in members {
        if m.stake == 0 || !seen.insert(m.finalizer) {
            return Err("zero stake or duplicate finalizer");
        }
        level.push(derive(
            "crosslink_zkp_epoch 2026-12-18 roster leaf v1",
            &[&m.wire()],
        ));
    }
    level.resize(members.len().next_power_of_two(), [0; 32]);
    while level.len() > 1 {
        level = level
            .chunks_exact(2)
            .map(|p| parent(&p[0], &p[1]))
            .collect();
    }
    Ok(level[0])
}

/// Canonical public wire, shared with the historical flat statement.
pub fn encode(st: &Statement) -> [u8; STATEMENT] {
    let mut out = [0u8; STATEMENT];
    let c = &st.context;
    let v = &c.vote;
    out[..32].copy_from_slice(&v.namespace);
    out[32..64].copy_from_slice(&v.tfc_hash);
    out[64..72].copy_from_slice(&v.height.to_le_bytes());
    out[72..76].copy_from_slice(&v.round.to_le_bytes());
    out[76..78].copy_from_slice(&c.seats.to_le_bytes());
    let mut i = 0;
    while i < c.bitmap.len() {
        let start = 78 + i * 4;
        out[start..start + 4].copy_from_slice(&c.bitmap[i].to_le_bytes());
        i += 1;
    }
    out[206..].copy_from_slice(&st.roster);
    out
}

/// Decode with the same width for every integer. Verification is separate.
pub fn decode(raw: &[u8]) -> Check<Statement> {
    if raw.len() != STATEMENT {
        return Err("bad statement length");
    }
    bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .reject_trailing_bytes()
        .deserialize(raw)
        .map_err(|_| "bad public statement")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seat {
    pub key: Vec<u8>,
    pub stake: u64,
    pub finalizer: [u8; 32],
    pub signature: Option<Vec<u8>>,
}

impl Seat {
    pub fn member(&self) -> Check<Member> {
        Ok(Member {
            key: self
                .key
                .as_slice()
                .try_into()
                .map_err(|_| "bad key length")?,
            stake: self.stake,
            finalizer: self.finalizer,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Batch {
    pub context: Context,
    pub rows: Vec<Seat>,
}

/// One seat with a deterministic, public test key. Never use these keys for
/// validator signing.
#[cfg(feature = "fixtures")]
pub fn fixture_seat(vote: &super::Vote, seat: u16, stake: u64, signs: bool) -> Seat {
    let seed = |context| blake3::derive_key(context, &seat.to_le_bytes());
    let secret = pq_blincs::FixtureKey::new(seed("crosslink TEST ONLY fixture seat"));
    let finalizer = seed("crosslink TEST ONLY fixture finalizer");
    Seat {
        key: secret.public().to_vec(),
        stake,
        finalizer,
        signature: signs.then(|| secret.sign(&vote.finalizer_message(&finalizer)).to_vec()),
    }
}

/// Two finalizers with a strict quorum only if both sign, as they do.
#[cfg(feature = "fixtures")]
pub fn fixture_pair() -> Batch {
    let vote = super::Vote {
        namespace: [9; 32],
        tfc_hash: [42; 32],
        height: 10,
        round: super::PRECOMMIT | 2,
    };
    let mut bitmap = [0; 32];
    bitmap[0] = 3;
    let seat = |i: u16| fixture_seat(&vote, i, u64::from(2 - i) * 0x1_0000_0001, true);
    Batch {
        context: Context {
            vote,
            seats: 2,
            bitmap,
        },
        rows: vec![seat(0), seat(1)],
    }
}

impl Batch {
    /// Check exact fixed and tagged fields before allocating rows. No vector
    /// allocation can depend on an unchecked count from the wire.
    pub fn parse(mut data: &[u8]) -> Check<Self> {
        fn take<'a>(data: &mut &'a [u8], n: usize) -> Check<&'a [u8]> {
            let (front, rest) = data.split_at_checked(n).ok_or("short batch")?;
            *data = rest;
            Ok(front)
        }
        fn length(data: &mut &[u8], n: u64) -> Check<()> {
            if take(data, 8)? == n.to_le_bytes() {
                Ok(())
            } else {
                Err("bad length")
            }
        }
        if data.len() > BATCH_LIMIT {
            return Err("batch too large");
        }
        let context: Context = bincode::DefaultOptions::new()
            .with_fixint_encoding()
            .reject_trailing_bytes()
            .deserialize(take(&mut data, 206)?)
            .map_err(|_| "bad batch header")?;
        context.check()?;
        length(&mut data, context.seats.into())?;
        let mut rows = Vec::with_capacity(context.seats.into());
        for _ in 0..context.seats {
            length(&mut data, PK_BYTES as u64)?;
            let member = Member::parse(take(&mut data, ROW)?)?;
            let signature = match take(&mut data, 1)?[0] {
                0 => None,
                1 => {
                    length(&mut data, SIG_BYTES as u64)?;
                    Some(take(&mut data, SIG_BYTES)?.to_vec())
                }
                _ => return Err("bad signature tag"),
            };
            rows.push(Seat {
                key: member.key.to_vec(),
                stake: member.stake,
                finalizer: member.finalizer,
                signature,
            });
        }
        if !data.is_empty() {
            return Err("trailing batch data");
        }
        Ok(Self { context, rows })
    }

    /// Structural admission only. Bounds give total < 2^74 and both
    /// products < 2^76, including a roster of 1,024 maximal u64 stakes.
    pub fn statement(&self) -> Check<Statement> {
        self.context.check()?;
        if self.rows.len() != usize::from(self.context.seats) {
            return Err("roster length mismatch");
        }
        let mut members = Vec::with_capacity(self.rows.len());
        let (mut total, mut signed) = (0u128, 0u128);
        for (i, row) in self.rows.iter().enumerate() {
            let m = row.member()?;
            members.push(m);
            total += u128::from(m.stake);
            let selected = self.context.selected(i as u16);
            let wanted = selected.then_some(SIG_BYTES);
            if row.signature.as_ref().map(Vec::len) != wanted {
                return Err("signature length or bitmap mismatch");
            }
            if selected {
                signed += u128::from(m.stake);
            }
        }
        if 3 * signed <= 2 * total {
            return Err("no strict quorum");
        }
        Ok(Statement {
            context: self.context.clone(),
            roster: roster_digest(&members)?,
        })
    }

    /// Independent raw-witness check for testing and audits. Recipients of
    /// compact proofs need never load this witness.
    pub fn check(&self) -> Check<Statement> {
        let st = self.statement()?;
        let message = |id| self.context.vote.finalizer_message(id);
        for row in &self.rows {
            if let Some(sig) = &row.signature {
                let key = row.member()?.key;
                let sig = sig
                    .as_slice()
                    .try_into()
                    .map_err(|_| "bad signature length")?;
                if !pq_blincs::verify(&key, &message(&row.finalizer), sig) {
                    return Err("invalid BLINCS signature");
                }
            }
        }
        Ok(st)
    }
}
