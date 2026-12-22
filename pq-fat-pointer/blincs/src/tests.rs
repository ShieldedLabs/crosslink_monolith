use super::*;

#[test]
fn wots_reference_vector() {
    // ShieldedLabs/blincs-paper, blincs_v2_kat.json, 2026-12-10-r2.
    let input = [0x33221100, 0x77665544, 0xbbaa9988, 0xffeeddcc];
    assert_eq!(
        digits(input),
        [
            1, 0, 0, 0, 1, 0, 2, 0, 3, 3, 1, 3, 3, 1, 1, 2, 1, 4, 4, 0, 3, 0, 2, 1, 0, 0, 1, 3, 2,
            4, 1, 2, 0, 0, 0, 2, 1, 0, 2, 4, 1, 2, 0, 0, 4, 0, 0, 0, 4, 3, 2, 1, 0, 3, 0, 0, 1, 2,
            0, 3, 2, 2, 1, 0,
        ]
    );
}

#[test]
fn unrank_matches_reference_including_boundaries() {
    let mut rng = blake3::Hasher::new().update(b"unrank").finalize_xof();
    for i in 0..128 {
        let mut d = [0; 16];
        rng.fill(&mut d);
        for bytes in [
            d,
            (1u128 << i).to_le_bytes(),
            ((1u128 << i) - 1).to_le_bytes(),
            [255; 16],
        ] {
            let actual = digits(words(&bytes));
            assert_eq!(actual, reference::digits_of(&bytes));
            assert_eq!(actual.iter().map(|&x| u32::from(x)).sum::<u32>(), 89);
        }
    }
}

#[test]
fn single_block_matches_blake3_xof() {
    fn compare<const N: usize>(input: &[u8], counter: u64) {
        let key = [97; 32];
        let mut expected = [0; 32];
        let mut reader = blake3::Hasher::new_keyed(&key).update(input).finalize_xof();
        reader.set_position(counter * 64);
        reader.fill(&mut expected);
        assert_eq!(
            xof(&words(&key), &words::<N>(input), counter),
            words(&expected)
        );
    }
    let msg: [u8; 64] = core::array::from_fn(|i| i as u8);
    for ctr in [0, 1, 1 << 32, 0x2d_cafe_1234_5678, (1 << 58) - 2] {
        compare::<4>(&msg[..16], ctr);
        compare::<8>(&msg[..32], ctr);
        compare::<16>(&msg, ctr);
    }
}

#[test]
fn trace_matches_epoch_on_arbitrary_signatures() {
    let mut rng = blake3::Hasher::new().update(b"trace").finalize_xof();
    for _ in 0..32 {
        let mut key = [0; 32];
        let mut msg = [0; 32];
        let mut sig = [0; SIG_BYTES];
        rng.fill(&mut key);
        rng.fill(&mut msg);
        rng.fill(&mut sig);
        let trace = reference::trace(&key, &msg, &sig);
        assert_eq!(root(&words(&key), &msg, &sig), words(&trace.root));
    }
}

#[cfg(feature = "fixtures")]
#[test]
fn fixture_verifies_and_corruption_is_rejected() {
    let sk = FixtureKey::new([42; 32]);
    let pk = sk.public();
    let msg = [23; 32];
    let sig = sk.sign(&msg);
    assert!(reference::verify(&pk, &msg, &sig));
    assert!(verify(&pk, &msg, &sig));
    let mut changed_pk = pk;
    changed_pk[0] ^= 1;
    assert!(!verify(&changed_pk, &msg, &sig));
    let mut changed_msg = msg;
    changed_msg[31] ^= 1;
    assert!(!verify(&pk, &changed_msg, &sig));
    // Include randomizer, FORS leaf and path, and all three WOTS and Merkle paths.
    for i in [0, 32, 48, 3104, 4128, 4256, 5280, 5408, 6432, 6655] {
        let mut bad = sig;
        bad[i] ^= 1;
        assert!(!verify(&pk, &msg, &bad), "corruption at {i} accepted");
    }
}

/// Compare the Lean schedules for all five digits on all 192 chains of
/// the upstream-checked vote. Rebuild the public root with the gated schedule.
#[test]
fn wots_schedule_agrees_with_lean() {
    let schedules: Vec<_> = include_str!("../../formal/wots.tsv").lines().collect();
    assert_eq!(schedules.len(), 5);
    let p = std::array::from_fn(|i| 0xa0 + i as u8);
    let msg = std::array::from_fn(|i| i as u8);
    let sig = include_bytes!("../tests/vote.sig");
    let trace = reference::trace(&p, &msg, sig);
    let key = words(&p);
    let msg_key = xof(&key, &words::<8>(sig), 1 << 54);
    let digest = xof(&key, &xof(&msg_key, &words::<8>(&msg), 0), 2 << 54);
    let mut tree = u64::from((digest[5] >> 16) | ((digest[6] & 0x3fff) << 16));
    let mut pos = 32 + 16 * 192;
    let mut node = words::<4>(&reference::digest_of(&trace.digits[0]).unwrap());

    for (layer, height) in reference::LAYERS.into_iter().enumerate() {
        let ds = digits(node);
        assert_eq!(ds, trace.digits[layer]);
        let layer = layer as u64;
        let leaf = tree & ((1 << height) - 1);
        tree >>= height;
        let address = (layer << 44) | (tree << 22) | (leaf << 8);
        let mut ends = [[0u32; 4]; 64];
        let mut counts = [0; 5];
        let mut hashes = 0;
        for (chain, digit) in ds.into_iter().enumerate() {
            counts[digit as usize] += 1;
            let start = words::<4>(&sig[pos..]);
            pos += 16;
            let counter = (9 << 54) | address | ((chain as u64) << 2);
            let mut gated = start;
            let mut flags = String::new();
            for step in 0..4 {
                let candidate = hash(&key, &gated, counter | step);
                if u64::from(digit) >= 4 - step {
                    gated = candidate;
                    flags.push('1');
                } else {
                    flags.push('0');
                }
            }
            let steps: Vec<_> = (4 - u64::from(digit)..4).collect();
            assert_eq!(
                schedules[digit as usize],
                format!("{digit}\t{flags}\t{steps:?}")
            );
            hashes += steps.len();
            let skipped = steps.iter().fold(start, |v, s| hash(&key, &v, counter | s));
            assert_eq!(gated, skipped);
            ends[chain] = gated;
        }
        assert_eq!(counts, [23, 14, 12, 9, 6]);
        assert_eq!(hashes, 89);
        let fold = (10 << 54) | (layer << 42) | (tree << 20) | (leaf << 6);
        let pk = quad_fold(&key, &mut ends, fold, 4);
        let path = &sig[pos..][..16 * height];
        pos += path.len();
        let parent = (11 << 54) | (layer << 40) | (tree << 18);
        node = climb(&key, pk, leaf, path, parent, 14);
    }
    assert_eq!(node, words(&trace.root));
    assert_eq!(node, root(&key, &msg, sig));
}
