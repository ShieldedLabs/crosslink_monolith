use std::string::String;
use std::sync::Mutex;
use std::{eprintln, format, vec};

use super::*;

const SEED: [u8; 32] = [7; 32];
const SCHEMES: [Scheme; 3] = [Scheme::Ed25519, Scheme::MlDsa44Ed25519, Scheme::Blincs];

/// `SecretKey::derive`'s key, made once a run, as a BLINCS key takes seconds.
pub(in crate::bft) fn hot_key(scheme: Scheme, seed: [u8; 32], index: u32) -> &'static SecretKey {
    static KEYS: Mutex<Vec<((Scheme, [u8; 32], u32), &'static SecretKey)>> = Mutex::new(Vec::new());
    let mut keys = KEYS.lock().unwrap();
    let id = (scheme, seed, index);
    if let Some((_, key)) = keys.iter().find(|(known, _)| *known == id) {
        return *key;
    }
    let key: &'static SecretKey = Box::leak(Box::new(SecretKey::derive(scheme, &seed, index).unwrap()));
    keys.push((id, key));
    key
}

/// The cold key of `cold_seed`, made once a run.
pub(in crate::bft) fn cold_key(cold_seed: [u8; 32]) -> &'static ColdSecretKey {
    static KEYS: Mutex<Vec<([u8; 32], &'static ColdSecretKey)>> = Mutex::new(Vec::new());
    let mut keys = KEYS.lock().unwrap();
    if let Some((_, key)) = keys.iter().find(|(known, _)| *known == cold_seed) {
        return *key;
    }
    let key: &'static ColdSecretKey = Box::leak(Box::new(ColdSecretKey::from_cold_seed(&cold_seed)));
    keys.push((cold_seed, key));
    key
}

fn hex_of(bytes: &[u8]) -> String {
    hex::encode(bytes)
}

fn unhex(text: &str) -> Vec<u8> {
    hex::decode(text).expect("hex")
}

#[test]
fn a_signature_verifies_only_for_its_key_message_and_context() {
    for scheme in SCHEMES {
        let key = hot_key(scheme, SEED, 0);
        let other = hot_key(scheme, SEED, 1);
        let public = key.public_key();
        let sig = key.sign(b"vote", b"height 5").unwrap();
        assert_eq!(sig.scheme(), scheme);
        assert!(public.verify(b"vote", b"height 5", &sig), "{scheme:?}");
        assert!(!public.verify(b"vote", b"height 6", &sig), "{scheme:?}: another message");
        assert!(!public.verify(b"proposal", b"height 5", &sig), "{scheme:?}: another context");
        assert!(!other.public_key().verify(b"vote", b"height 5", &sig), "{scheme:?}: another key");
        assert!(key.sign(&[0; MAX_CONTEXT_BYTES + 1], b"x").is_err());
        assert!(public.verify(&[1; MAX_CONTEXT_BYTES], b"m", &key.sign(&[1; MAX_CONTEXT_BYTES], b"m").unwrap()));
    }
}

#[test]
fn keys_and_signatures_read_back_from_their_tagged_bytes_and_nothing_else_does() {
    for scheme in SCHEMES {
        let key = hot_key(scheme, SEED, 0);
        let public = key.public_key();
        let sig = key.sign(b"c", b"m").unwrap();
        let (public_bytes, sig_bytes) = (public.to_bytes(), sig.to_bytes());
        assert_eq!(public_bytes.len(), 1 + scheme.public_key_len());
        assert_eq!(sig_bytes.len(), 1 + scheme.signature_len());
        assert_eq!(PublicKey::from_bytes(&public_bytes), Some(public.clone()));
        assert_eq!(Signature::from_bytes(&sig_bytes), Some(sig.clone()));
        assert_eq!(Signature::from_bytes(&sig_bytes[..sig_bytes.len() - 1]), None, "short");
        let mut long = sig_bytes.clone();
        long.push(0);
        assert_eq!(Signature::from_bytes(&long), None, "long");
        let mut unknown = public_bytes.clone();
        unknown[0] = 0xff;
        assert_eq!(PublicKey::from_bytes(&unknown), None, "unknown tag");
        assert!(public_bytes.len() <= MAX_TAGGED_PUBLIC_KEY_BYTES && sig_bytes.len() <= MAX_TAGGED_SIGNATURE_BYTES);
        assert_eq!(Scheme::tagged_signature_len(sig_bytes[0]), Some(sig_bytes.len()));
        assert!(public.verify_tagged(b"c", b"m", &sig_bytes));
        assert!(!public.verify_tagged(b"c", b"m", &sig_bytes[..sig_bytes.len() - 1]), "short");
        assert!(!public.verify_tagged(b"c", b"m", &long), "long");
        let tagged = TaggedSignature::from_bytes(&sig_bytes).unwrap();
        assert_eq!(tagged.as_bytes(), &sig_bytes[..]);
        assert_eq!(tagged, TaggedSignature::from(&sig));
        assert_eq!(TaggedSignature::from_bytes(&long), None, "long");
    }
    // Bonsai's tag is retired, not reused.
    assert_eq!(Scheme::from_tag(2), None);
}

/// The sizes the plan and the composite draft give: ML-DSA-44's (FIPS 204, table 2) and the
/// hybrid's 1,344-byte key and 2,484-byte signature (draft-ietf-lamps-pq-composite-sigs, table
/// of sizes, id-MLDSA44-Ed25519-SHA512).
#[test]
fn hybrid_sizes_are_the_drafts() {
    assert_eq!((ML_DSA_44_PUBLIC_KEY_BYTES, ML_DSA_44_SIGNATURE_BYTES), (1312, 2420));
    assert_eq!((HYBRID_PUBLIC_KEY_BYTES, HYBRID_SIGNATURE_BYTES), (1344, 2484));
    // The longest key is the hybrid's and the longest signature BLINCS's.
    assert_eq!((MAX_TAGGED_PUBLIC_KEY_BYTES, MAX_TAGGED_SIGNATURE_BYTES), (1345, 4949));
}

/// What a BLINCS hot key signs for a vote is what `pq-fat-pointer` proves. `prover_message` is
/// `Vote::finalizer_message` of `pq-fat-pointer/statement/src/lib.rs`, written out here with the
/// reference `blake3` crate. Votes, namespaces and the key are random; a signature of a random vote
/// verifies in the prover's own verifier over the prover's 32 bytes, and refuses a change to any
/// field, the signer's identity included.
#[test]
fn fuzz_a_blincs_hot_key_signs_votes_as_the_prover_proves_them() {
    use crate::bft::{BftHeight64, PubKeyID, TFCHash, Vote, VoteNamespace, VOTE_SIGNATURE_CONTEXT};
    use rand::{rngs::StdRng, RngExt, SeedableRng};
    let seed: u64 = rand::random();
    eprintln!("seed {seed}");
    let mut rng = StdRng::seed_from_u64(seed);

    let prover_message = |vote: &Vote, namespace: &[u8; 32]| {
        let round = vote.round as u32 | if vote.typ { 1 << 31 } else { 0 };
        let mut h = blake3::Hasher::new_derive_key("crosslink_zkp_epoch 2026-12-18 identity v1");
        h.update(namespace).update(&vote.value.0).update(&vote.height.0.to_le_bytes()).update(&round.to_le_bytes());
        *blake3::keyed_hash(h.finalize().as_bytes(), &vote.validator_address.0).as_bytes()
    };
    let random_vote = |rng: &mut StdRng| Vote {
        validator_address: PubKeyID(rng.random()),
        value: TFCHash(rng.random()),
        height: BftHeight64(rng.random::<u64>() >> rng.random_range(0..64)),
        typ: rng.random(),
        round: (rng.random::<u32>() >> rng.random_range(1..32)) as i32,
    };

    for _ in 0..100_000 {
        let (vote, namespace) = (random_vote(&mut rng), VoteNamespace(rng.random()));
        assert_eq!(
            blincs_vote_message(&namespace.signed_vote_bytes(&vote.to_bytes())),
            prover_message(&vote, &namespace.0),
            "{vote:?} {}",
            hex_of(&namespace.0)
        );
    }

    let mut refused = [0u32; 6];
    let key = SecretKey::derive(Scheme::Blincs, &rng.random(), rng.random()).unwrap();
    let PublicKey::Blincs(public) = key.public_key() else { unreachable!() };
    while refused.iter().any(|&count| count < 8) {
        let (mut vote, mut namespace) = (random_vote(&mut rng), VoteNamespace(rng.random()));
        let signature = key.sign(VOTE_SIGNATURE_CONTEXT, &namespace.signed_vote_bytes(&vote.to_bytes())).unwrap();
        let Signature::Blincs(body) = &signature else { unreachable!() };
        assert!(pq_blincs::verify(&public, &prover_message(&vote, &namespace.0), body));
        let verifies = |vote: &Vote, namespace: &VoteNamespace| {
            key.public_key().verify(VOTE_SIGNATURE_CONTEXT, &namespace.signed_vote_bytes(&vote.to_bytes()), &signature)
        };
        assert!(verifies(&vote, &namespace));
        let changed = rng.random_range(0..refused.len());
        match changed {
            0 => vote.value.0[rng.random_range(0..32)] ^= 1 << rng.random_range(0..8),
            1 => vote.height.0 ^= 1 << rng.random_range(0..64),
            2 => vote.round ^= 1 << rng.random_range(0..31),
            3 => vote.typ = !vote.typ,
            4 => vote.validator_address.0[rng.random_range(0..32)] ^= 1 << rng.random_range(0..8),
            _ => namespace.0[rng.random_range(0..32)] ^= 1 << rng.random_range(0..8),
        }
        assert!(!verifies(&vote, &namespace), "field {changed}");
        refused[changed] += 1;
    }
}

/// Neither half of a hybrid signature can be taken off and used alone: each verifies only as
/// part of the hybrid, over the composite message, and a signature with either half replaced
/// (by zeros, or by that half of another valid signature) is refused.
#[test]
fn stripping_or_swapping_either_half_is_refused() {
    let key = SecretKey::derive(Scheme::MlDsa44Ed25519, &SEED, 0).unwrap();
    let SecretKey::MlDsa44Ed25519(hybrid) = &key else { unreachable!() };
    let public = key.public_key();
    let Signature::MlDsa44Ed25519(sig) = key.sign(b"vote", b"height 5").unwrap() else { unreachable!() };
    let Signature::MlDsa44Ed25519(other) = key.sign(b"vote", b"height 6").unwrap() else { unreachable!() };
    let (ml_dsa, ed25519) = sig.split_at(ML_DSA_44_SIGNATURE_BYTES);
    for (what, half) in [("ML-DSA", 0..ML_DSA_44_SIGNATURE_BYTES), ("Ed25519", ML_DSA_44_SIGNATURE_BYTES..HYBRID_SIGNATURE_BYTES)] {
        let mut zeroed = sig.clone();
        zeroed[half.clone()].fill(0);
        assert!(!public.verify(b"vote", b"height 5", &Signature::MlDsa44Ed25519(zeroed)), "{what} half zeroed");
        let mut swapped = sig.clone();
        swapped[half.clone()].copy_from_slice(&other[half]);
        assert!(!public.verify(b"vote", b"height 5", &Signature::MlDsa44Ed25519(swapped)), "{what} half from another message");
    }
    // The Ed25519 half is no Ed25519-scheme signature under the hybrid's Ed25519 key, nor a
    // plain Ed25519 signature of the message.
    let ed_key = PublicKey::Ed25519(hybrid.public.ed25519());
    let ed_sig = Signature::Ed25519(ed25519.try_into().unwrap());
    assert!(!ed_key.verify(b"vote", b"height 5", &ed_sig));
    let ed_verifier = ed25519_zebra::VerificationKey::try_from(hybrid.public.ed25519()).unwrap();
    let raw = ed25519_zebra::Signature::from(<[u8; 64]>::try_from(ed25519).unwrap());
    assert!(ed_verifier.verify(&raw, b"height 5").is_err());
    // The ML-DSA half is no plain ML-DSA-44 signature of the message, in its context or in none.
    let ml_sig: &[u8; ML_DSA_44_SIGNATURE_BYTES] = ml_dsa.try_into().unwrap();
    let ml_key = ml_dsa_44::PublicKey::try_from_bytes(hybrid.public.as_bytes()[..ML_DSA_44_PUBLIC_KEY_BYTES].try_into().unwrap()).unwrap();
    assert!(!ml_key.verify(b"height 5", ml_sig, b"vote"));
    assert!(!ml_key.verify(b"height 5", ml_sig, b""));
    // Each half does verify over the composite message, as the draft defines it.
    let composite = composite_message(HYBRID_LABEL, b"vote", &hash(b"height 5")).unwrap();
    assert!(ml_key.verify(&composite, ml_sig, HYBRID_LABEL));
    assert!(ed_verifier.verify(&raw, &composite).is_ok());
}

/// A hybrid key whose Ed25519 half is no curve point verifies nothing, and is not decoded again
/// for each signature.
#[test]
fn a_hybrid_key_with_a_bad_ed25519_half_verifies_nothing() {
    let key = SecretKey::derive(Scheme::MlDsa44Ed25519, &SEED, 0).unwrap();
    let sig = key.sign(b"c", b"m").unwrap();
    let mut bytes = *match key.public_key() {
        PublicKey::MlDsa44Ed25519(public) => public,
        PublicKey::Ed25519(_) | PublicKey::Blincs(_) => unreachable!(),
    }
    .as_bytes();
    // y = 2 has no x on the curve.
    bytes[ML_DSA_44_PUBLIC_KEY_BYTES..].copy_from_slice(&{
        let mut y = [0u8; 32];
        y[0] = 2;
        y
    });
    let broken = PublicKey::MlDsa44Ed25519(HybridPublicKey::from_bytes(bytes));
    assert!(!broken.verify(b"c", b"m", &sig));
    assert!(!broken.verify(b"c", b"m", &sig));
}

/// The composite draft's own known answer for MLDSA44-Ed25519-SHA512 (draft-ietf-lamps-pq-
/// composite-sigs-15, appendix E, copied into `testdata/composite_mldsa44_ed25519.json`, not
/// computed here): its private key `mldsaSeed || ed25519 secret` gives its public key through
/// this module's key generation, and its signatures over `m`, with an empty context and with
/// its sample context, verify under this module's composite verification with SHA-512 as the
/// pre-hash and the draft's label. This holds the framing (prefix, label, context length and
/// context), ML-DSA-44's key generation and context, and both encodings to an outside source;
/// only the pre-hash and the label differ in the hybrid.
#[test]
fn composite_draft_known_answer() {
    use sha2::{Digest, Sha512};
    let kat: serde_json::Value = serde_json::from_str(include_str!("../testdata/composite_mldsa44_ed25519.json")).unwrap();
    let field = |name: &str| unhex(kat[name].as_str().unwrap());
    let (sk, m, ctx) = (field("sk"), field("m"), field("ctx"));
    let key = HybridSecretKey::from_seeds(sk[..32].try_into().unwrap(), sk[32..].try_into().unwrap());
    assert_eq!(&key.public.as_bytes()[..], &field("pk")[..]);
    const LABEL: &[u8] = b"COMPSIG-MLDSA44-Ed25519-SHA512";
    let digest = Sha512::digest(&m);
    for (context, signature) in [(&b""[..], field("s")), (&ctx[..], field("sWithContext"))] {
        let composite = composite_message(LABEL, context, &digest).unwrap();
        let signature: [u8; HYBRID_SIGNATURE_BYTES] = signature.try_into().unwrap();
        assert!(key.public.verify_composite(LABEL, &composite, &signature), "context {}", context.len());
        assert!(!key.public.verify_composite(HYBRID_LABEL, &composite, &signature), "another label");
        // Signing the same composite message here verifies too (the draft's own signatures are
        // randomized, so the bytes differ).
        let ours = key.sign_composite(LABEL, &composite).unwrap();
        assert!(key.public.verify_composite(LABEL, &composite, &ours));
    }
    // m' as the draft's appendix D builds it, for the empty context: prefix, label, 00, PH(m).
    let composite = composite_message(LABEL, b"", &digest).unwrap();
    assert_eq!(hex_of(&composite[..32]), "436f6d706f73697465416c676f726974686d5369676e61747572657332303235");
    assert_eq!(&composite[32..32 + LABEL.len()], LABEL);
    assert_eq!(composite[32 + LABEL.len()], 0);
}

/// The hybrid's encoding is pinned: votes, certificates and hot-key certificates carry it. The
/// keys and signatures come from BLAKE3 derivations and deterministic signing, so all are
/// recorded from the code; [`composite_draft_known_answer`] holds the framing and encodings to
/// the draft, and [`hybrid_matches_libcrux`] holds the ML-DSA half to a second implementation.
#[test]
fn hybrid_encoding_is_pinned() {
    let key = SecretKey::derive(Scheme::MlDsa44Ed25519, &SEED, 0).unwrap();
    let public = key.public_key().to_bytes();
    let sig = key.sign(b"Crosslink/test", b"message").unwrap().to_bytes();
    assert_eq!((public[0], sig[0]), (3, 3));
    assert_eq!(format!("{:?}", key.public_key()), "PublicKey(MlDsa44Ed25519, f331c285e11d750cad8710cbea527d647d8d9858884a698ce5b65cd421926fc3.. Ed25519 b6a9104ef9f7f42fdf6c8bdf97f31d8334cceb5c14a1cede90602433d86cfd98 BLAKE3 7adc7941046fa5ae212acc6410174b80b11b8d7e4da2b0ab2600ea1f8b4ee1ff)");
    assert_eq!(hex_of(&hash(&sig)), "cf65c5c2e38312ada4faedee2c40412f101a0e244d2ab3af8cd9f5d40404ebb9");
    // `M'` for this signature, by hand: prefix, label, context length and context, BLAKE3 of the
    // message (BLAKE3's own hash of "message", from the reference `blake3` crate).
    let mut expected = b"CompositeAlgorithmSignatures2025Crosslink hot key v1".to_vec();
    expected.push(14);
    expected.extend_from_slice(b"Crosslink/test");
    expected.extend_from_slice(blake3::hash(b"message").as_bytes());
    assert_eq!(composite_message(HYBRID_LABEL, b"Crosslink/test", &hash(b"message")).unwrap(), expected);
}

/// The hybrid's ML-DSA-44 half against `libcrux-ml-dsa` 0.0.13, a second implementation: the
/// same seed gives the same public key, deterministic signatures of composite messages under the
/// hybrid's label are byte for byte the same, each verifies the other's, and each refuses the
/// other's signature with one bit flipped.
#[test]
fn hybrid_matches_libcrux() {
    use libcrux_ml_dsa::ml_dsa_44 as libcrux;
    for index in 0..8u32 {
        let key = SecretKey::derive(Scheme::MlDsa44Ed25519, &SEED, index).unwrap();
        let SecretKey::MlDsa44Ed25519(hybrid) = &key else { unreachable!() };
        let mut seed = [0u8; 32];
        derive(HYBRID_ML_DSA_CONTEXT, &derivation_input(Scheme::MlDsa44Ed25519, &SEED, index), &mut seed);
        let theirs_key = libcrux::generate_key_pair(seed);
        let ours_public = &hybrid.public.as_bytes()[..ML_DSA_44_PUBLIC_KEY_BYTES];
        assert_eq!(theirs_key.verification_key.as_slice(), ours_public, "public key, index {index}");
        let message = format!("vote {index}");
        let composite = composite_message(HYBRID_LABEL, b"Crosslink/test", &hash(message.as_bytes())).unwrap();
        let ours = hybrid.ml_dsa.try_sign_with_seed(&[0; 32], &composite, HYBRID_LABEL).unwrap();
        let theirs = libcrux::sign(&theirs_key.signing_key, &composite, HYBRID_LABEL, [0; 32]).unwrap();
        assert_eq!(&ours[..], theirs.as_slice(), "deterministic signature, index {index}");
        let ours_key = ml_dsa_44::PublicKey::try_from_bytes(ours_public.try_into().unwrap()).unwrap();
        assert!(ours_key.verify(&composite, theirs.as_ref(), HYBRID_LABEL));
        assert!(libcrux::verify(&theirs_key.verification_key, &composite, HYBRID_LABEL, &libcrux::MLDSA44Signature::new(ours)).is_ok());
        for bit in [0usize, 8 * 1000 + 3, 8 * ML_DSA_44_SIGNATURE_BYTES - 1] {
            let mut flipped = ours;
            flipped[bit / 8] ^= 1 << (bit % 8);
            assert!(!ours_key.verify(&composite, &flipped, HYBRID_LABEL), "fips204 accepted bit {bit}");
            assert!(
                libcrux::verify(&theirs_key.verification_key, &composite, HYBRID_LABEL, &libcrux::MLDSA44Signature::new(flipped)).is_err(),
                "libcrux accepted bit {bit}"
            );
        }
    }
}

/// Wycheproof's ML-DSA-44 verification vectors (`testdata/mldsa_44_verify_test.json`, trimmed
/// from C2SP/wycheproof `testvectors_v1/mldsa_44_verify_test.json`, SHA-256 `f70759c9...0d9e`,
/// fetched 2026-12-18): every vector is accepted or refused as the file says, by the pinned
/// `fips204` as the hybrid calls it.
#[test]
fn wycheproof_ml_dsa_44_verify() {
    let file: serde_json::Value = serde_json::from_str(include_str!("../testdata/mldsa_44_verify_test.json")).unwrap();
    let (mut valid, mut invalid) = (0, 0);
    for group in file["testGroups"].as_array().unwrap() {
        let public = unhex(group["publicKey"].as_str().unwrap());
        let key = <[u8; ML_DSA_44_PUBLIC_KEY_BYTES]>::try_from(&public[..])
            .ok()
            .and_then(|public| ml_dsa_44::PublicKey::try_from_bytes(public).ok());
        for test in group["tests"].as_array().unwrap() {
            let (id, result) = (test["tcId"].as_u64().unwrap(), test["result"].as_str().unwrap());
            let (msg, sig) = (unhex(test["msg"].as_str().unwrap()), unhex(test["sig"].as_str().unwrap()));
            let ctx = test["ctx"].as_str().map(unhex).unwrap_or_default();
            let accepted = key.as_ref().is_some_and(|key| {
                <&[u8; ML_DSA_44_SIGNATURE_BYTES]>::try_from(&sig[..]).is_ok_and(|sig| key.verify(&msg, sig, &ctx))
            });
            match result {
                "valid" => (assert!(accepted, "tcId {id}"), valid += 1),
                "invalid" => (assert!(!accepted, "tcId {id}"), invalid += 1),
                other => panic!("tcId {id}: result {other}"),
            };
        }
    }
    assert_eq!((valid, invalid), (77, 103));
}

/// Wycheproof's ML-DSA-44 signing vectors from a seed (`testdata/mldsa_44_sign_seed_test.json`,
/// trimmed from C2SP/wycheproof `testvectors_v1/mldsa_44_sign_seed_test.json`, SHA-256
/// `cc12df1c...b8cd`, fetched 2026-12-18): each seed gives the file's public key, and each
/// signing vector gives the file's signature (an all-zero `rnd` where the file gives none, as
/// the hybrid signs) or, for a context over 255 bytes, an error. Vectors on FIPS 204's internal
/// interface are counted, not run: the hybrid signs through the external interface only.
#[test]
fn wycheproof_ml_dsa_44_sign_seed() {
    let file: serde_json::Value = serde_json::from_str(include_str!("../testdata/mldsa_44_sign_seed_test.json")).unwrap();
    let (mut checked, mut skipped, mut bad_seeds) = (0, 0, 0);
    for group in file["testGroups"].as_array().unwrap() {
        let seed = unhex(group["privateSeed"].as_str().unwrap());
        let Ok(seed) = <[u8; 32]>::try_from(&seed[..]) else {
            for test in group["tests"].as_array().unwrap() {
                assert_eq!(test["result"], "invalid", "a seed that is not 32 bytes");
                bad_seeds += 1;
            }
            continue;
        };
        let (public, key) = ml_dsa_44::KG::keygen_from_seed(&seed);
        assert_eq!(hex_of(&public.into_bytes()), group["publicKey"].as_str().unwrap().to_lowercase());
        for test in group["tests"].as_array().unwrap() {
            let id = test["tcId"].as_u64().unwrap();
            let flags: Vec<&str> = test["flags"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).collect();
            if flags.contains(&"Internal") {
                skipped += 1;
                continue;
            }
            let msg = unhex(test["msg"].as_str().unwrap());
            let ctx = test["ctx"].as_str().map(unhex).unwrap_or_default();
            let rnd: [u8; 32] = test["rnd"].as_str().map(|rnd| unhex(rnd).try_into().unwrap()).unwrap_or([0; 32]);
            let signed = key.try_sign_with_seed(&rnd, &msg, &ctx);
            match test["result"].as_str().unwrap() {
                "valid" => assert_eq!(hex_of(&signed.expect("signs")), test["sig"].as_str().unwrap().to_lowercase(), "tcId {id}"),
                "invalid" => assert!(signed.is_err(), "tcId {id}"),
                other => panic!("tcId {id}: result {other}"),
            }
            checked += 1;
        }
    }
    eprintln!("Wycheproof ML-DSA-44 signing: {checked} checked, {skipped} internal skipped, {bad_seeds} bad seeds refused");
    assert_eq!(checked + skipped + bad_seeds, 86);
    assert!(checked >= 60, "{checked}");
}

/// `derive` against the `derive_key` cases of BLAKE3's published test vectors
/// (`test_vectors/test_vectors.json` in github.com/BLAKE3-team/BLAKE3, copied from that file,
/// not computed here): the input is `input_len` bytes, byte `i` being `i % 251`, under the
/// file's context string, and the expected output is the file's 131 extended bytes.
#[test]
fn derive_matches_blake3_published_vectors() {
    const CONTEXT: &str = "BLAKE3 2019-12-27 16:29:52 test vectors context";
    const CASES: [(usize, &str); 3] = [
        (0, "2cc39783c223154fea8dfb7c1b1660f2ac2dcbd1c1de8277b0b0dd39b7e50d7d905630c8be290dfcf3e6842f13bddd573c098c3f17361f1f206b8cad9d088aa4a3f746752c6b0ce6a83b0da81d59649257cdf8eb3e9f7d4998e41021fac119deefb896224ac99f860011f73609e6e0e4540f93b273e56547dfd3aa1a035ba6689d89a0"),
        (65, "51fd05c3c1cfbc8ed67d139ad76f5cf8236cd2acd26627a30c104dfd9d3ff8a82b02e8bd36d8498a75ad8c8e9b15eb386970283d6dd42c8ae7911cc592887fdbe26a0a5f0bf821cd92986c60b2502c9be3f98a9c133a7e8045ea867e0828c7252e739321f7c2d65daee4468eb4429efae469a42763f1f94977435d10dccae3e3dce88d"),
        (1025, "effaa245f065fbf82ac186839a249707c3bddf6d3fdda22d1b95a3c970379bcb5d31013a167509e9066273ab6e2123bc835b408b067d88f96addb550d96b6852dad38e320b9d940f86db74d398c770f462118b35d2724efa13da97194491d96dd37c3c09cbef665953f2ee85ec83d88b88d11547a6f911c8217cca46defa2751e7f3ad"),
    ];
    for (input_len, expected) in CASES {
        let input: Vec<u8> = (0..input_len).map(|i| (i % 251) as u8).collect();
        let mut out = [0u8; 131];
        derive(CONTEXT, &input, &mut out);
        assert_eq!(hex_of(&out), expected, "input_len {input_len}");
    }
}

/// The derivations and [`hash`] agree with the reference `blake3` crate, the implementation
/// `blake3-servil-core` was forked from.
#[test]
fn derivations_match_the_reference_blake3_crate() {
    let cold = ColdPublicKey::Blincs([0x5a; BLINCS_PUBLIC_KEY_BYTES]);
    assert_eq!(
        crate::bft::identity::cold_key_hash(&cold),
        blake3::derive_key(crate::bft::identity::COLD_KEY_CONTEXT, &cold.to_bytes())
    );
    let mut ours = [0u8; 64];
    derive(SIGNING_KEY_CONTEXT, b"key material", &mut ours);
    let mut reference = [0u8; 64];
    blake3::Hasher::new_derive_key(SIGNING_KEY_CONTEXT).update(b"key material").finalize_xof().fill(&mut reference);
    assert_eq!(ours, reference);
    for len in [0usize, 1, 64, 65, 1025] {
        let data = vec![0xa5u8; len];
        assert_eq!(&hash(&data), blake3::hash(&data).as_bytes(), "{len} bytes");
    }
}

/// The known answers of `pq-fat-pointer/blincs/tests/vote.json`, which its own tests hold to a
/// reference signer: the seed gives the key, and signing gives each signature byte for byte. Any
/// changed bit of a signature, key or message is refused, and so is a signature that names any
/// shape but the finalizers'.
#[test]
fn blincs_known_answers() {
    use rand::{rngs::StdRng, RngExt, SeedableRng};
    let seed: u64 = rand::random();
    eprintln!("seed {seed}");
    let mut rng = StdRng::seed_from_u64(seed);

    let kat: serde_json::Value =
        serde_json::from_str(include_str!("../../../../../pq-fat-pointer/blincs/tests/vote.json")).unwrap();
    let vectors = kat.as_array().unwrap();
    assert_eq!(vectors.len(), 3);
    let field = |vector: &serde_json::Value, name: &str| unhex(vector[name].as_str().unwrap());
    // Every vector is of one seed.
    let seed: [u8; 32] = field(&vectors[0], "seed").try_into().unwrap();
    let signer = blincs_signer::BlincsSigner::from_seed(&seed, blincs_signer::Layers::FINALIZER);
    let public = *signer.public_key();
    for vector in vectors {
        assert_eq!((field(vector, "shape4"), field(vector, "seed")), (BLINCS_SHAPE.to_vec(), seed.to_vec()));
        assert_eq!(field(vector, "vk"), public);
        let (context, message, signature) = (field(vector, "ctx"), field(vector, "msg"), field(vector, "sig"));
        let opt_rand: [u8; 32] = field(vector, "opt_rand").try_into().unwrap();
        assert_eq!(hex_of(&signer.sign(&opt_rand, &context, &message)[..]), hex_of(&signature), "{}", vector["name"]);
        assert!(blincs_verifies(&public, &context, &message, &signature));

        for _ in 0..200 {
            let (mut key, mut message, mut signature) = (public, message.clone(), signature.clone());
            let field: &mut [u8] = match rng.random_range(0..4) {
                0 => &mut key,
                1 if !message.is_empty() => &mut message,
                _ => &mut signature,
            };
            let bit = rng.random_range(0..8 * field.len());
            field[bit / 8] ^= 1 << (bit % 8);
            assert!(!blincs_verifies(&key, &context, &message, &signature), "{} bit {bit}", vector["name"]);
        }
        const OTHER_SHAPES: [([u8; 4], &str); 9] = [
            ([0x31, 0x16, 0x00, 0x08], "[12, 22]"),
            ([0x29, 0x18, 0x00, 0x08], "[10, 24]"),
            ([0x21, 0x1a, 0x00, 0x08], "[8, 26]"),
            ([0x51, 0x0e, 0x00, 0x08], "[20, 14]"),
            ([0x3a, 0x54, 0x00, 0x08], "[14, 20, 1]"),
            ([0x39, 0x54, 0x00, 0x08], "a height for a third layer it lacks"),
            ([0x39, 0x14, 0x00, 0x0c], "bit 26"),
            ([0x39, 0x14, 0x00, 0x00], "version 0"),
            ([0x39, 0x14, 0x00, 0x10], "version 2"),
        ];
        for (shape, name) in OTHER_SHAPES {
            let mut signature = signature.clone();
            signature[..4].copy_from_slice(&shape);
            assert!(!blincs_verifies(&public, &context, &message, &signature), "{name}");
        }
    }
}

/// A cold key signs with its context bound as an Ed25519 hot key's is, and its signature
/// verifies only for its key, message and context. One message gives one signature.
#[test]
fn a_cold_signature_verifies_only_for_its_key_message_and_context() {
    let cold = cold_key(SEED);
    let other = cold_key([8; 32]);
    let public = cold.public_key();
    let sig = cold.sign(b"cert", b"version 5").unwrap();
    assert!(public.verify(b"cert", b"version 5", &sig));
    assert!(!public.verify(b"cert", b"version 6", &sig), "another message");
    assert!(!public.verify(b"cerT", b"version 5", &sig), "another context");
    assert!(!other.public_key().verify(b"cert", b"version 5", &sig), "another key");
    assert_eq!(cold.sign(b"cert", b"version 5").unwrap(), sig);
    // BLINCS itself is given the context and the message.
    let ColdPublicKey::Blincs(key) = public;
    let ColdSignature::Blincs(body) = &sig;
    assert!(blincs_verify::VerifyingKey::from_bytes(key).verify(b"cert", b"version 5", &body[..]).is_ok());
    assert!(matches!(cold.sign(&[0; MAX_CONTEXT_BYTES + 1], b"x"), Err(Error::ContextTooLong)));
    assert!(public.verify(&[1; MAX_CONTEXT_BYTES], b"m", &cold.sign(&[1; MAX_CONTEXT_BYTES], b"m").unwrap()));
    assert!(!public.verify(&[1; MAX_CONTEXT_BYTES + 1], b"m", &sig));
}

/// A hot or cold key made from its seed and its tree is the key made from the seed alone. Another
/// key's tree gives no key, and a damaged one a key that never gives out a signature its public
/// key refuses.
#[test]
fn a_key_made_from_its_tree_signs_as_the_seed_does() {
    let cold = cold_key(SEED);
    let kept = ColdSecretKey::from_cold_seed_and_tree(&SEED, cold.tree()).unwrap();
    assert_eq!(kept.public_key(), cold.public_key());
    assert_eq!(kept.sign(b"cert", b"m").unwrap(), cold.sign(b"cert", b"m").unwrap());

    let hot = hot_key(Scheme::Blincs, SEED, 1);
    let kept = SecretKey::derive_from_tree(&SEED, 1, hot.blincs_tree().unwrap()).unwrap();
    assert_eq!(kept.public_key(), hot.public_key());
    assert_eq!(kept.sign(b"c", b"m").unwrap(), hot.sign(b"c", b"m").unwrap());

    assert!(ColdSecretKey::from_cold_seed_and_tree(&SEED, &cold.tree()[1..]).is_none(), "short");
    let mut damaged = cold.tree().to_vec();
    // Every other node. The first is checked against the seed when the key is made.
    for byte in damaged.iter_mut().skip(16).step_by(32) {
        *byte ^= 1;
    }
    assert!(ColdSecretKey::from_cold_seed_and_tree(&SEED, cold_key([8; 32]).tree()).is_none(), "another key's");
    let wrong = ColdSecretKey::from_cold_seed_and_tree(&SEED, &damaged).unwrap();
    assert_ne!(wrong.public_key(), cold.public_key());
    for i in 0..16u8 {
        match wrong.sign(b"cert", &[i]) {
            Ok(sig) => assert!(wrong.public_key().verify(b"cert", &[i], &sig)),
            Err(error) => assert!(matches!(error, Error::BadBlincsSignature), "{error:?}"),
        }
    }
}

/// BLINCS's tag is 4, for hot and cold keys alike, and the cold-key parsers take no other.
#[test]
fn cold_keys_are_blincs_alone() {
    let cold = cold_key(SEED);
    let public = cold.public_key();
    let sig = cold.sign(b"c", b"m").unwrap();
    let (public_bytes, sig_bytes) = (public.to_bytes(), sig.to_bytes());
    assert_eq!((public_bytes[0], public_bytes.len()), (4, 25));
    assert_eq!((sig_bytes[0], sig_bytes.len()), (4, 4949));
    assert_eq!(Scheme::from_tag(4), Some(Scheme::Blincs));
    assert_eq!(ColdPublicKey::from_bytes(&public_bytes), Some(public));
    assert_eq!(ColdSignature::from_bytes(&sig_bytes), Some(sig.clone()));
    assert_eq!(ColdSignature::from_bytes(&sig_bytes[..sig_bytes.len() - 1]), None, "short");
    assert_eq!(ColdPublicKey::tagged_len(4), Some(25));
    assert_eq!(ColdSignature::tagged_len(4), Some(4949));
    assert_eq!((Scheme::tagged_public_key_len(4), Scheme::tagged_signature_len(4)), (Some(25), Some(4949)));
    for scheme in [Scheme::Ed25519, Scheme::MlDsa44Ed25519] {
        let hot = SecretKey::derive(scheme, &SEED, 0).unwrap();
        assert_eq!(ColdPublicKey::from_bytes(&hot.public_key().to_bytes()), None, "{scheme:?}");
        assert_eq!(ColdSignature::from_bytes(&hot.sign(b"c", b"m").unwrap().to_bytes()), None, "{scheme:?}");
        assert_eq!((ColdPublicKey::tagged_len(scheme as u8), ColdSignature::tagged_len(scheme as u8)), (None, None));
    }
    // One seed gives unrelated hot and cold keys, and neither verifies the other's signature.
    let hot = hot_key(Scheme::Blincs, SEED, 0);
    assert_ne!(hot.public_key().to_bytes(), public_bytes);
    assert!(!hot.public_key().verify_tagged(b"c", b"m", &sig_bytes));
    let hot_sig = ColdSignature::from_bytes(&hot.sign(b"c", b"m").unwrap().to_bytes()).unwrap();
    assert!(!public.verify(b"c", b"m", &hot_sig));
}

#[test]
fn a_signature_of_one_scheme_never_verifies_under_another() {
    let ed = SecretKey::derive(Scheme::Ed25519, &SEED, 0).unwrap();
    let hybrid = SecretKey::derive(Scheme::MlDsa44Ed25519, &SEED, 0).unwrap();
    let ed_sig = ed.sign(b"c", b"m").unwrap();
    let hybrid_sig = hybrid.sign(b"c", b"m").unwrap();
    assert!(!hybrid.public_key().verify(b"c", b"m", &ed_sig));
    assert!(!ed.public_key().verify(b"c", b"m", &hybrid_sig));
    // Nor under the Ed25519 key that is the hybrid's own Ed25519 half.
    assert!(!PublicKey::Ed25519(hybrid.public_key().ed25519_part().unwrap()).verify(b"c", b"m", &hybrid_sig));
}

/// The derivation is pinned: a wallet recovers its keys from the seed alone, so a change to it
/// would lose them. Recorded from the code.
#[test]
fn derived_keys_are_pinned() {
    let ed = SecretKey::derive(Scheme::Ed25519, &SEED, 0).unwrap().public_key();
    assert_eq!(format!("{ed:?}"), "PublicKey(Ed25519, 8e235237924f09cfb9d938b87d383cae2d27f7dd93599013b3b41d2e9b789178)");
    let SecretKey::MlDsa44Ed25519(hybrid) = SecretKey::derive(Scheme::MlDsa44Ed25519, &SEED, 0).unwrap() else { unreachable!() };
    let mut input = [0u8; 38];
    input[0] = Scheme::MlDsa44Ed25519 as u8;
    input[6..].copy_from_slice(&SEED);
    assert_eq!(input, derivation_input(Scheme::MlDsa44Ed25519, &SEED, 0));
    // The halves' seeds are BLAKE3's `derive_key` of the same input under their two contexts,
    // computed here with the reference `blake3` crate.
    let (ml_dsa_half, _) = ml_dsa_44::KG::keygen_from_seed(&blake3::derive_key(HYBRID_ML_DSA_CONTEXT, &input));
    assert_eq!(&ml_dsa_half.into_bytes()[..], &hybrid.public.as_bytes()[..ML_DSA_44_PUBLIC_KEY_BYTES]);
    let ed_half = SecretKey::Ed25519(ed25519_zebra::SigningKey::from(blake3::derive_key(HYBRID_ED25519_CONTEXT, &input)));
    assert_eq!(ed_half.public_key().ed25519_part(), Some(hybrid.public.ed25519()));
    // A BLINCS key's seed, likewise.
    let seed = blake3::derive_key("Crosslink hot key v1 BLINCS seed", &derivation_input(Scheme::Blincs, &SEED, 0));
    let SecretKey::Blincs(blincs_key) = hot_key(Scheme::Blincs, SEED, 0) else { unreachable!() };
    assert_eq!(blincs_key.seed, seed);
}

/// Times making a key, signing and verifying for each scheme. Run with
/// `cargo test --release -p zcash_primitives -- --ignored --nocapture bench_`.
#[test]
#[ignore]
fn bench_signature_schemes() {
    use std::time::Instant;
    for scheme in SCHEMES {
        let started = Instant::now();
        let key = SecretKey::derive(scheme, &SEED, 0).unwrap();
        let keygen = started.elapsed();
        let public = key.public_key();
        const N: u32 = 200;
        let started = Instant::now();
        let sigs: Vec<Signature> = (0..N).map(|i| key.sign(b"bench", &i.to_le_bytes()).unwrap()).collect();
        let sign = started.elapsed() / N;
        let started = Instant::now();
        for (i, sig) in (0..N).zip(&sigs) {
            assert!(public.verify(b"bench", &i.to_le_bytes(), sig));
        }
        let verify = started.elapsed() / N;
        let started = Instant::now();
        let fresh = PublicKey::from_bytes(&public.to_bytes()).unwrap();
        assert!(fresh.verify(b"bench", &0u32.to_le_bytes(), &sigs[0]));
        let first_verify = started.elapsed();
        eprintln!(
            "{scheme:?}: key {keygen:?}, sign {sign:?}, verify {verify:?} (first, decoding the key: {first_verify:?}), public key {} B, signature {} B",
            scheme.public_key_len(),
            scheme.signature_len(),
        );
    }
}

const OTHER_SHAPE_CONTEXT: &[u8] = b"other shape";
const OTHER_SHAPE_MESSAGE: &[u8] = b"signed by a key of one shape";
const OTHER_SHAPE_RANDOMNESS: &str = "Crosslink test BLINCS randomness";

/// A bond key's signature and a hot key's, each by its own key.
fn signatures_of_both_shapes() -> (BlincsBondKey, Box<[u8; BLINCS_BOND_SIGNATURE_BYTES]>, [u8; BLINCS_PUBLIC_KEY_BYTES], Box<[u8; BLINCS_SIGNATURE_BYTES]>) {
    let bond = BlincsBondKey::from_seed([1; 32], OTHER_SHAPE_RANDOMNESS);
    let bond_signature = bond.sign(OTHER_SHAPE_CONTEXT, OTHER_SHAPE_MESSAGE).unwrap();
    let hot = hot_key(Scheme::Blincs, SEED, 0);
    let (PublicKey::Blincs(hot_public), Signature::Blincs(hot_signature)) = (hot.public_key(), hot.sign(OTHER_SHAPE_CONTEXT, OTHER_SHAPE_MESSAGE).unwrap()) else {
        unreachable!("a BLINCS hot key")
    };
    (bond, bond_signature, hot_public, hot_signature)
}

/// A bond signature is of the bonds' shape and a hot or cold key's of the finalizers': neither
/// verifies as the other, though each is its own key's. A key of another shape whose signatures
/// are as long as a bond's (13 under 15) signs none that a bond key would take. No scheme a hot or
/// cold key may have takes the bond tag.
#[test]
fn blincs_signature_of_another_shape_is_refused() {
    let (bond, bond_signature, hot_public, hot_signature) = signatures_of_both_shapes();
    assert!(!blincs_verifies(&bond.public_key(), OTHER_SHAPE_CONTEXT, OTHER_SHAPE_MESSAGE, &bond_signature[..]), "a bond signature as a hot key's");
    assert!(!blincs_bond_verifies(&hot_public, OTHER_SHAPE_CONTEXT, OTHER_SHAPE_MESSAGE, &hot_signature[..]), "a hot key's signature as a bond's");

    let other = blincs_signer::BlincsSigner::from_seed(&[2; 32], blincs_signer::Layers::new(13, 15));
    let other_signature = other.sign(&[3; 32], OTHER_SHAPE_CONTEXT, OTHER_SHAPE_MESSAGE);
    assert_eq!(other_signature.len(), BLINCS_BOND_SIGNATURE_BYTES);
    assert!(!blincs_bond_verifies(other.public_key(), OTHER_SHAPE_CONTEXT, OTHER_SHAPE_MESSAGE, &other_signature), "a signature of 13 under 15");

    assert_eq!(Scheme::from_tag(BLINCS_BOND_TAG), None);
    assert_eq!(Scheme::tagged_signature_len(BLINCS_BOND_TAG), None);
    assert_eq!(Scheme::tagged_public_key_len(BLINCS_BOND_TAG), None);
}

#[test]
fn blincs_signature_of_another_shape_is_refused_control() {
    let (bond, bond_signature, hot_public, hot_signature) = signatures_of_both_shapes();
    assert!(blincs_bond_verifies(&bond.public_key(), OTHER_SHAPE_CONTEXT, OTHER_SHAPE_MESSAGE, &bond_signature[..]));
    assert!(bond_signature.starts_with(&BLINCS_BOND_SHAPE));
    assert!(blincs_verifies(&hot_public, OTHER_SHAPE_CONTEXT, OTHER_SHAPE_MESSAGE, &hot_signature[..]));

    // blincs-verify takes the other shape's signature under its own key: only the shape refuses it.
    let other = blincs_signer::BlincsSigner::from_seed(&[2; 32], blincs_signer::Layers::new(13, 15));
    let other_signature = other.sign(&[3; 32], OTHER_SHAPE_CONTEXT, OTHER_SHAPE_MESSAGE);
    assert!(blincs_verify::VerifyingKey::from_bytes(*other.public_key()).verify(OTHER_SHAPE_CONTEXT, OTHER_SHAPE_MESSAGE, &other_signature).is_ok());

    assert_eq!(Scheme::from_tag(Scheme::Blincs as u8), Some(Scheme::Blincs));
    // A bond key's tree is 2^6 nodes, and makes the key again.
    assert_eq!(bond.tree().len(), BLINCS_BOND_TREE_BYTES);
    let kept = BlincsBondKey::from_seed_and_tree([1; 32], bond.tree(), OTHER_SHAPE_RANDOMNESS).unwrap();
    assert_eq!(kept.public_key(), bond.public_key());
}
