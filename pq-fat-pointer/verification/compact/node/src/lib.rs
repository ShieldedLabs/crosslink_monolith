//! Bind v5 certificates to externally trusted Zebra data. The chain chooses
//! the roster snapshot and authenticates the BLINCS key registry. Neither a
//! submitted statement nor an Epoch test-key helper supplies either one.
#![forbid(unsafe_code)]

use pq_statement::compact::{self as wire, Member, STATEMENT};
use pq_statement::{Context, MAX, Statement, Vote};
use std::collections::BTreeMap;
pub use zcash_primitives::bft::{BftHeight64, FatPointerToTFC, PubKeyID};
use zcash_primitives::bft::{FAT_POINTER_SIGNATURES_MAX, ZK_SEATS_MAX};
pub use zebra_chain::block::Block;
pub use zebra_state::new_network::bft::VotingRoster;

/// The trusted state lookup must be for exactly the vote's BFT height.
/// A PoW header height, the current tip and the next roster are not substitutes.
#[derive(Clone, Copy)]
pub struct VotingAt<'a> {
    pub height: BftHeight64,
    pub voting: &'a VotingRoster,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    WrongSnapshot,
    UnsupportedQuorumRule,
    UnsupportedRoster,
    UnsupportedCertificate,
    InvalidVote,
    UnknownSigner,
    DuplicateSigner,
    OutOfOrderSigner,
    MissingKey,
    InvalidRoster,
    InvalidBitmap,
    WrongContext,
}

/// Only the constructors below can choose the binding policy.
#[derive(Debug, Clone)]
pub struct Expected {
    wire: [u8; STATEMENT],
    committed: bool,
}

enum Selection<'a> {
    Block(&'a FatPointerToTFC),
    Submitted,
}

impl Expected {
    /// Recommended block path. Pin the signer set from the authenticated block citation.
    pub fn from_block(
        block: &Block,
        state: VotingAt<'_>,
        key: impl FnMut(&PubKeyID) -> Option<[u8; 48]>,
    ) -> Result<Self, Error> {
        if block.header.logical_version() < 5 {
            return Err(Error::UnsupportedCertificate);
        }
        Self::from_pointer(&block.fat_pointer_to_tfc, state, key)
    }

    /// Also accepts a stripped hash-based certificate. The bitmap survives
    /// stripping. The two signature roots are never used as roster roots.
    pub fn from_pointer(
        fp: &FatPointerToTFC,
        state: VotingAt<'_>,
        key: impl FnMut(&PubKeyID) -> Option<[u8; 48]>,
    ) -> Result<Self, Error> {
        Self::read(
            &fp.vote_for_block_without_finalizer_public_key,
            state,
            key,
            Selection::Block(fp),
        )
    }

    /// For a trusted vote request *before* any signer set is committed.
    /// Never call this on behalf of a block. Use from_block there.
    pub fn for_vote(
        template: &[u8; 44],
        state: VotingAt<'_>,
        key: impl FnMut(&PubKeyID) -> Option<[u8; 48]>,
    ) -> Result<Self, Error> {
        Self::read(template, state, key, Selection::Submitted)
    }

    fn read(
        template: &[u8; 44],
        state: VotingAt<'_>,
        mut key: impl FnMut(&PubKeyID) -> Option<[u8; 48]>,
        selection: Selection<'_>,
    ) -> Result<Self, Error> {
        let vote = Vote {
            namespace: state.voting.vote_namespace.0,
            tfc_hash: template[..32].try_into().unwrap(),
            height: u64::from_le_bytes(template[32..40].try_into().unwrap()),
            round: u32::from_le_bytes(template[40..44].try_into().unwrap()),
        };
        if vote.height != state.height.0 {
            return Err(Error::WrongSnapshot);
        }
        if vote.height == 0 || vote.round & pq_statement::PRECOMMIT == 0 {
            return Err(Error::InvalidVote);
        }
        if !state.voting.strict_quorum {
            return Err(Error::UnsupportedQuorumRule);
        }
        let n = state.voting.roster.len();
        if !(1..=usize::from(MAX)).contains(&n) {
            return Err(Error::UnsupportedRoster);
        }
        let mut by_id = BTreeMap::new();
        let mut members = Vec::with_capacity(n);
        for (i, row) in state.voting.roster.iter().enumerate() {
            if by_id.insert(row.pub_key.0, i).is_some() {
                return Err(Error::InvalidRoster);
            }
            members.push(Member {
                key: key(&row.pub_key).ok_or(Error::MissingKey)?,
                stake: row.stake,
            });
        }

        let mut bitmap = [0u32; 32];
        let committed = match selection {
            Selection::Submitted => false,
            Selection::Block(fp) => {
                if let Some(zk) = &fp.zk {
                    if !fp.signatures.is_empty() || n > ZK_SEATS_MAX || n > u16::BITS as usize {
                        return Err(Error::UnsupportedCertificate);
                    }
                    bitmap[0] = u32::from(zk.bitmap);
                } else {
                    if fp.signatures.len() > FAT_POINTER_SIGNATURES_MAX {
                        return Err(Error::UnsupportedCertificate);
                    }
                    let mut next = 0;
                    for sig in &fp.signatures {
                        let i = *by_id.get(&sig.pub_key.0).ok_or(Error::UnknownSigner)?;
                        let bit = 1 << (i % 32);
                        if bitmap[i / 32] & bit != 0 {
                            return Err(Error::DuplicateSigner);
                        }
                        if i < next {
                            return Err(Error::OutOfOrderSigner);
                        }
                        next = i + 1;
                        bitmap[i / 32] |= bit;
                    }
                }
                if bitmap == [0; 32] {
                    return Err(Error::InvalidBitmap);
                }
                true
            }
        };
        let context = Context {
            vote,
            seats: n as u16,
            bitmap,
        };
        context.check().map_err(|_| Error::InvalidBitmap)?;
        let st = Statement {
            context,
            roster: wire::roster_digest(&members).map_err(|_| Error::InvalidRoster)?,
        };
        Ok(Self {
            wire: wire::encode(&st),
            committed,
        })
    }

    /// The 128 bitmap bytes in an uncommitted template are placeholders.
    /// A true second component means the statement must match *every* byte.
    pub fn inputs(&self) -> (&[u8; STATEMENT], bool) {
        (&self.wire, self.committed)
    }

    /// Compare raw public data only. The result still needs a proof.
    pub fn bind(&self, submitted: &[u8]) -> Result<Statement, Error> {
        if !compact::matches_expected(&self.wire, self.committed, submitted) {
            return Err(Error::WrongContext);
        }
        let st = wire::decode(submitted).map_err(|_| Error::WrongContext)?;
        st.context.check().map_err(|_| Error::InvalidBitmap)?;
        if st.context.bitmap == [0; 32] {
            return Err(Error::InvalidBitmap);
        }
        Ok(st)
    }

    /// Execute the v5 driver with the caller's chosen cryptographic backend.
    pub fn verify<K: compact::Kernel>(&self, submitted: &[u8], proof: &[u8]) -> bool {
        compact::verify_for::<K>(
            5,
            1,
            &[1, 1, 0, 0],
            &self.wire,
            self.committed,
            submitted,
            proof,
        )
    }
}
