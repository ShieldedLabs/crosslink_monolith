//! A certificate in the byte formats of the BLINCS quorum prover (`pq-fat-pointer`, its v5 flat
//! proofs): what a prover reads to make a proof, and what a node checks one against.
//!
//! A node makes the [`statement`] itself, from a certificate's vote and signer bitmap and from the
//! roster its own chain gives the height. It needs no signature for that, so a proof that verifies
//! against the statement stands for the signatures.

use std::collections::BTreeSet;
use std::vec::Vec;

use super::scheme::{derive, PublicKey, Signature, BLINCS_PUBLIC_KEY_BYTES, BLINCS_SIGNATURE_BYTES};
use super::{FatPointerToTFC, VoteNamespace, SIGNER_BITMAP_LEN};

#[cfg(test)]
mod tests;

/// The statement's vote, seat count and signer bitmap, which a prover's input opens with too.
const CONTEXT_BYTES: usize = 206;
pub const STATEMENT_BYTES: usize = CONTEXT_BYTES + 32;
/// The most seats one proof covers.
const MAX_SEATS: usize = 1024;

/// What a proof of the certificate with vote `bft_info` and signers `signer_bitmap` shows, where
/// `roster` is the height's voting roster, each member's hot key and stake in seat order.
///
/// `None` for a certificate no proof can cover: the vote is the genesis TFC's or no precommit, a
/// bit is set past the roster, the signers are no quorum, a hot key is not BLINCS, a member has no
/// stake, or two members have one hot key.
pub fn statement(
    bft_info: &[u8; 44],
    signer_bitmap: &[u8; SIGNER_BITMAP_LEN],
    vote_namespace: &VoteNamespace,
    roster: &[(&PublicKey, u64)],
) -> Option<[u8; STATEMENT_BYTES]> {
    let precommit = bft_info[43] & 0x80 != 0;
    if !precommit || bft_info[32..40] == [0; 8] || roster.is_empty() || roster.len() > MAX_SEATS {
        return None;
    }

    let signed = |seat: usize| signer_bitmap.get(seat / 8).is_some_and(|byte| byte >> (seat % 8) & 1 == 1);
    if (roster.len()..8 * SIGNER_BITMAP_LEN).any(signed) {
        return None;
    }

    let mut keys = BTreeSet::new();
    let (mut total_stake, mut signed_stake) = (0u128, 0u128);
    let mut level: Vec<[u8; 32]> = Vec::with_capacity(roster.len().next_power_of_two());
    for (seat, (key, stake)) in roster.iter().enumerate() {
        let PublicKey::Blincs(key) = key else { return None };
        if *stake == 0 || !keys.insert(key) {
            return None;
        }
        total_stake += u128::from(*stake);
        if signed(seat) {
            signed_stake += u128::from(*stake);
        }
        let mut row = [0; BLINCS_PUBLIC_KEY_BYTES + 8];
        row[..BLINCS_PUBLIC_KEY_BYTES].copy_from_slice(key);
        row[BLINCS_PUBLIC_KEY_BYTES..].copy_from_slice(&stake.to_le_bytes());
        level.push(derived("crosslink_zkp_epoch 2026-12-18 roster leaf v1", &row));
    }
    if 3 * signed_stake <= 2 * total_stake {
        return None;
    }
    level.resize(roster.len().next_power_of_two(), [0; 32]);
    while level.len() > 1 {
        level = level
            .chunks_exact(2)
            .map(|pair| derived("crosslink_zkp_epoch 2026-12-18 roster node v1", &pair.concat()))
            .collect();
    }

    let mut out = [0; STATEMENT_BYTES];
    out[..32].copy_from_slice(&vote_namespace.0);
    out[32..76].copy_from_slice(bft_info);
    out[76..78].copy_from_slice(&(roster.len() as u16).to_le_bytes());
    out[78..78 + SIGNER_BITMAP_LEN].copy_from_slice(signer_bitmap);
    out[CONTEXT_BYTES..].copy_from_slice(&level[0]);
    Some(out)
}

/// The prover's input for `pointer`: its [`statement`] without the roster's digest, then every seat
/// with its stake and its signature, if it signed. `None` where there is no statement. The
/// signatures are not checked here; the prover checks them.
pub fn prover_input(
    pointer: &FatPointerToTFC,
    vote_namespace: &VoteNamespace,
    roster: &[(&PublicKey, u64)],
) -> Option<Vec<u8>> {
    let certificate = &pointer.certificate;
    let bft_info = &pointer.vote_for_block_without_finalizer_public_key;
    let statement = statement(bft_info, certificate.signer_bitmap(), vote_namespace, roster)?;

    let row_bytes = 8 + BLINCS_PUBLIC_KEY_BYTES + 8 + 1;
    let mut out = Vec::with_capacity(
        CONTEXT_BYTES + 8 + roster.len() * row_bytes + certificate.len() * (8 + BLINCS_SIGNATURE_BYTES),
    );
    let push_len = |out: &mut Vec<u8>, len: usize| out.extend_from_slice(&(len as u64).to_le_bytes());
    out.extend_from_slice(&statement[..CONTEXT_BYTES]);
    push_len(&mut out, roster.len());
    let mut signers = certificate.iter().peekable();
    for (seat, (key, stake)) in roster.iter().enumerate() {
        let PublicKey::Blincs(key) = key else { return None };
        push_len(&mut out, key.len());
        out.extend_from_slice(key);
        out.extend_from_slice(&stake.to_le_bytes());
        match signers.next_if(|(position, _)| *position == seat) {
            None => out.push(0),
            Some((_, signature)) => {
                let Some(Signature::Blincs(signature)) = Signature::from_bytes(signature.as_bytes()) else { return None };
                out.push(1);
                push_len(&mut out, signature.len());
                out.extend_from_slice(&signature[..]);
            }
        }
    }
    Some(out)
}

fn derived(context: &str, material: &[u8]) -> [u8; 32] {
    let mut out = [0; 32];
    derive(context, material, &mut out);
    out
}
