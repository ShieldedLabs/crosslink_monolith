//! A fixed valid BLINCS-128 vector for the guest's exact 32-byte message size.
//! Generated with crosslink_zkp_epoch::blincs::SigningKey::from_seed using the
//! public test seed from ShieldedLabs/blincs-paper blincs_v2_kat.json
//! (2026-12-10-r2, bytes 0x2a..=0x49 || 0xa0..=0xbf), with opt_rand all zero.
//! The public key is the KAT's pk. The signature on this new message was also
//! checked by the upstream blincs_ref.py verify function (Git blob
//! 0543834c9054cfc4da5a23f3ab7835d771ccb336, 560 compression calls).
#[test]
fn reference_vote() {
    let mut pk = [0u8; 48];
    pk[..32].copy_from_slice(&std::array::from_fn::<_, 32, _>(|i| 0xa0 + i as u8));
    pk[32..].copy_from_slice(&[
        0x6f, 0x0a, 0x0d, 0xa6, 0xf4, 0x08, 0xa0, 0x13, 0x22, 0x0a, 0xb7, 0xbb, 0xba, 0x9c, 0x00,
        0xbb,
    ]);
    let vote = std::array::from_fn(|i| i as u8);
    let sig = include_bytes!("vote.sig");
    assert!(pq_blincs::verify(&pk, &vote, sig));
    assert!(!pq_blincs::verify(&pk, &[0; 32], sig));
    pk[47] ^= 1;
    assert!(!pq_blincs::verify(&pk, &vote, sig));
}
