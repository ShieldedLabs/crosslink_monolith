use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::println;

use rand::{RngExt, SeedableRng};
use rand_xorshift::XorShiftRng;

use super::*;
use crate::bft::{
    scheme::TaggedSignature, tfc_body_id, BcBlockHeader, BftHeight, BftHeight64, BlockHeight64, HashKeys,
    PubKeyID, SlashForkConfig, TFCHash, TFC,
};

/// A pointer to the TFC at `height` that the roster seats `signers` signed: `None` unless the
/// seats strictly increase and are below the certificate's 128.
fn try_pointer(height: u32, signers: &[u8]) -> Option<FatPointerToTFC> {
    let signed = signers
        .iter()
        .map(|&i| (usize::from(i), TaggedSignature::ed25519([i + 1; 64])));
    let mut digest = [7; 32];
    digest[..4].copy_from_slice(&height.to_le_bytes());
    Some(FatPointerToTFC::from_parts(TFCHash(digest), BftHeight64(height.into()), 0, Certificate::from_signers(signed)?))
}

fn pointer(height: u32, signers: &[u8]) -> FatPointerToTFC {
    try_pointer(height, signers).expect("increasing seats below 128")
}

fn leaf(pointer: &FatPointerToTFC) -> Option<Leaf> {
    Leaf::from_pointer(pointer)
}

#[test]
fn exact_vote_and_ordered_roster_positions() {
    let fp = pointer(42, &[0, 3, 9]);
    let expected = leaf(&fp).unwrap();
    assert_eq!(
        &expected.bytes()[..44],
        &fp.vote_for_block_without_finalizer_public_key
    );
    assert_eq!(&expected.bytes()[44..46], &[9, 2]);
    assert_eq!(&expected.bytes()[46..76], &[0; 30]);
    assert_eq!(&expected.bytes()[76..], &fp.certificate.signatures_digest());

    // A certificate names each seat once and in order, so a repeated or out-of-order seat has no
    // pointer; one nobody signed has no leaf above the genesis TFC.
    for invalid in [&[0, 0][..], &[3, 0], &[0, 128]] {
        assert!(try_pointer(42, invalid).is_none());
    }
    assert!(leaf(&pointer(42, &[])).is_none());
    let mut other = fp.clone();
    other.vote_for_block_without_finalizer_public_key[43] = 0;
    assert!(leaf(&other).is_none());
    other = fp.clone();
    other.vote_for_block_without_finalizer_public_key[40] ^= 1;
    assert_ne!(leaf(&other).unwrap().digest(), expected.digest());
    other = pointer(42, &[0, 3, 9]);
    let mut signatures = other.certificate.signatures().to_vec();
    let mut changed = signatures[1].as_bytes().to_vec();
    changed[63] ^= 1;
    signatures[1] = TaggedSignature::from_bytes(&changed).unwrap();
    other.certificate = Certificate::from_parts(*other.certificate.signer_bitmap(), signatures).unwrap();
    assert_ne!(leaf(&other).unwrap().digest(), expected.digest());
    assert!(leaf(&FatPointerToTFC::null()).is_none());
    assert!(leaf(&pointer(0, &[])).is_some());
}

#[test]
fn repeats_skips_and_sibling_branches() {
    let mut pow = History::new(Layer::Pow);
    pow.extend(None).unwrap();
    assert_eq!(pow.count(), 0);
    pow.extend(leaf(&pointer(0, &[]))).unwrap();
    let mut sibling = pow.clone();
    pow.extend(leaf(&pointer(3, &[1, 2]))).unwrap();
    sibling.extend(leaf(&pointer(3, &[1, 3]))).unwrap();
    assert_ne!(pow.root(), sibling.root());
    let snapshot = pow.clone();
    pow.extend(leaf(&pointer(3, &[1, 2]))).unwrap();
    assert!(pow.extend(leaf(&pointer(3, &[1, 3]))).is_err());
    assert!(pow.extend(leaf(&pointer(2, &[1, 2]))).is_err());
    assert!(pow.extend(None).is_err());
    assert_eq!(pow, snapshot);
    let mut bft = History::new(Layer::Bft);
    bft.extend(leaf(&pointer(0, &[]))).unwrap();
    assert!(bft.extend(leaf(&pointer(2, &[1, 2]))).is_err());
    assert!(bft.extend(leaf(&pointer(0, &[]))).is_err());
    bft.extend(leaf(&pointer(1, &[1, 2]))).unwrap();
    assert_eq!(bft.count(), 2);
}

#[test]
fn rightmost_path_matches_full_rebuild_and_restores() {
    for layer in [Layer::Pow, Layer::Bft] {
        let mut history = History::new(layer);
        let mut leaves = Vec::new();
        for count in 0..=129 {
            if count != 0 {
                let next = leaf(&pointer(count, &[0, 5, 10])).unwrap();
                leaves.push(next.digest());
                history.extend(Some(next)).unwrap();
            }
            let mut nodes = leaves.clone();
            let mut empty = [0; 32];
            for _ in 0..DEPTH {
                if nodes.len() % 2 == 1 {
                    nodes.push(empty);
                }
                nodes = nodes
                    .chunks_exact(2)
                    .map(|p| layer.node(&p[0], &p[1]))
                    .collect();
                empty = layer.node(&empty, &empty);
            }
            let root = nodes.first().copied().unwrap_or(empty);
            assert_eq!(root, history.root());
            let mut encoded = history.checkpoint();
            assert_eq!(
                History::restore(layer, &encoded, root).as_ref(),
                Some(&history)
            );
            assert!(History::restore(layer, &encoded[..encoded.len() - 1], root).is_none());
            *encoded.last_mut().unwrap() ^= 1;
            assert!(History::restore(layer, &encoded, root).is_none());
            encoded.push(0);
            assert!(History::restore(layer, &encoded, root).is_none());
        }
    }
}

fn random_bytes<const N: usize>(rng: &mut XorShiftRng) -> [u8; N] {
    let mut bytes = [0; N];
    rng.fill(&mut bytes[..]);
    bytes
}

fn random_certificate(rng: &mut XorShiftRng) -> Certificate {
    let density = rng.random_range(0.01..1.0);
    let mut seats: Vec<usize> = (0..128).filter(|_| rng.random_bool(density)).collect();
    if seats.is_empty() {
        seats.push(rng.random_range(0..128));
    }
    Certificate::from_signers(seats.into_iter().map(|seat| (seat, TaggedSignature::ed25519(random_bytes(rng)))))
        .expect("increasing seats below 128")
}

fn random_tfc(rng: &mut XorShiftRng) -> TFC {
    let height: u32 = rng.random_range(0..80);
    let mut history = History::new(Layer::Bft);
    let mut parent = FatPointerToTFC::null();
    for parent_height in 0..height {
        let (round, certificate) = match parent_height {
            0 => (0, Certificate::EMPTY),
            _ => (rng.random::<u32>() >> 1, random_certificate(rng)),
        };
        parent = FatPointerToTFC::from_parts(
            TFCHash(random_bytes(rng)), BftHeight64(parent_height.into()), round, certificate,
        );
        history.extend(leaf(&parent)).unwrap();
    }
    let headers = (0..rng.random_range(0..4))
        .map(|_| BcBlockHeader {
            version: 4,
            prev_block: crate::block::BlockHash(random_bytes(rng)),
            merkle_root: random_bytes(rng),
            final_sapling_root: random_bytes(rng),
            time: rng.random(),
            bits: rng.random(),
            nonce: random_bytes(rng),
            solution: random_bytes::<16>(rng).to_vec(),
        })
        .collect();
    let slashforks = (0..rng.random_range(0..3))
        .map(|_| SlashForkConfig {
            pow_activation_height: BlockHeight64(rng.random()),
            bft_certificate_height: BftHeight64(rng.random()),
            terminated_finalizers: vec![PubKeyID(random_bytes(rng))],
        })
        .collect();
    let mut tfc = TFC {
        version: 0,
        height: BftHeight(height),
        previous_block_fat_ptr: parent,
        fat_pointer_history_root: [0; 32],
        fat_pointer_history_path: Vec::new(),
        headers,
        slashforks,
        do_not_include_until_bc_height: BlockHeight64(rng.random()),
    };
    tfc.set_parent_history(&history);
    tfc
}

/// No two bodies share an id, though the hash leaves the parent's certificate out: a body with
/// anything but the committed certificate and path is refused, under an id of its own.
#[test]
fn fuzz_one_body_for_each_tfc_hash() {
    let seed = RandomState::new().hash_one(0_u8);
    println!("fuzz_one_body_for_each_tfc_hash seed {seed}");
    let mut rng = XorShiftRng::seed_from_u64(seed);
    let [mut in_ledger, mut in_pointer, mut in_path, mut cut, mut extended, mut other_certificate] = [0; 6];

    for _ in 0..4000 {
        let tfc = random_tfc(&mut rng);
        let bytes = tfc.zcash_serialize_to_vec().unwrap();
        let mut ledger = Vec::new();
        tfc.write_ledger_bytes(&mut ledger).unwrap();
        assert_eq!(bytes[..ledger.len()], ledger[..]);
        assert_eq!(TFC::from_canonical_bytes(&bytes).as_ref(), Some(&tfc));
        let id = tfc_body_id(&bytes);
        assert_eq!(id, tfc.blake3_hash());
        let mut hasher = HashKeys::default().value_id.hasher();
        hasher.update(&ledger);
        assert_eq!(id.0, *hasher.finalize().as_bytes());

        let path_at = bytes.len() - 1 - 32 * tfc.fat_pointer_history_path.len();
        for _ in 0..8 {
            let mut changed = bytes.clone();
            let mut ledger_changed = false;
            match rng.random_range(0..6) {
                kind @ 0..=2 => {
                    let (range, count) = match kind {
                        0 => (0..ledger.len(), &mut in_ledger),
                        1 => (ledger.len()..path_at, &mut in_pointer),
                        _ => (path_at..bytes.len(), &mut in_path),
                    };
                    changed[rng.random_range(range)] ^= 1 << rng.random_range(0..8);
                    ledger_changed = kind == 0;
                    *count += 1;
                }
                3 => {
                    changed.truncate(rng.random_range(0..bytes.len()));
                    cut += 1;
                }
                4 => {
                    changed.extend((0..rng.random_range(1..100)).map(|_| rng.random::<u8>()));
                    extended += 1;
                }
                _ => {
                    let mut other = tfc.clone();
                    other.previous_block_fat_ptr.certificate = random_certificate(&mut rng);
                    if other == tfc {
                        continue;
                    }
                    assert_eq!(other.blake3_hash(), id);
                    changed = other.zcash_serialize_to_vec().unwrap();
                    other_certificate += 1;
                }
            }
            assert_ne!(tfc_body_id(&changed), id);
            if !ledger_changed {
                assert!(TFC::from_canonical_bytes(&changed).is_none());
            }
        }
    }
    for count in [in_ledger, in_pointer, in_path, cut, extended, other_certificate] {
        assert!(count > 3000, "each kind of change is tried often: {count}");
    }
}
