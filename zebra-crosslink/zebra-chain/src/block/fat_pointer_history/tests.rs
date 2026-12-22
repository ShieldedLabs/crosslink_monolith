use super::*;
use crate::block::Certificate;
use zcash_primitives::bft::{scheme::TaggedSignature, BftHeight64, TFCHash};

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
    assert_eq!(&expected.bytes()[76..], &fat_pointer_signatures_digest(&fp));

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
