//! The fixture pair holds real signatures over each finalizer's own message.
use crosslink_engine::flat::{
    recursion::v5 as merge,
    v5,
};
use pq_statement::compact::{self as wire, Batch, Seat};
use pq_statement::{Context, PRECOMMIT, Vote};

#[global_allocator]
static ALLOCATOR: allocator::Jemalloc = allocator::Jemalloc;

fn pair() -> Batch {
    wire::fixture_pair()
}
fn synthetic(n: usize) -> Batch {
    let mut rows = Vec::new();
    let mut bitmap = [0u32; 32];
    for i in 0..n {
        let mut finalizer = [7; 32];
        finalizer[..8].copy_from_slice(&(i as u64).to_le_bytes());
        bitmap[i / 32] |= 1 << (i % 32);
        rows.push(Seat {
            key: vec![7; 24],
            stake: u64::MAX,
            finalizer,
            signature: Some(vec![0; 4948]),
        });
    }
    Batch {
        context: Context {
            seats: n as u16,
            bitmap,
            vote: Vote {
                namespace: [1; 32],
                tfc_hash: [2; 32],
                height: 10,
                round: PRECOMMIT,
            },
        },
        rows,
    }
}
#[test]
fn wide_stakes_strict_quorum_and_exact_slices() {
    let mut b = synthetic(3);
    b.rows[2].signature = None;
    b.context.bitmap[0] = 3;
    let mut public = wire::encode(&pq_statement::Statement {
        context: b.context.clone(),
        roster: [0; 32],
    });
    const HINTS: usize = 2 * wire::HINT;
    let mut payload = Vec::new();
    for row in &b.rows {
        payload.extend(row.member().unwrap().wire());
    }
    payload.extend([33; HINTS]);
    payload.extend([9, 10, 11]);
    assert!(b.statement().is_err());
    assert_eq!(compact::prefix_len(&public, &payload), 0);
    b.rows[2].stake -= 1;
    payload[2 * wire::ROW + 24] -= 1;
    public = wire::encode(&b.statement().unwrap());
    let (rows, hints, rest) = compact::admit(&public, &payload).unwrap();
    assert_eq!(rows.len(), 3 * wire::ROW);
    assert_eq!(hints, &[33; HINTS]);
    assert_eq!(rest, &[9, 10, 11]);
    assert_eq!([rows, hints, rest].concat(), payload);
    for n in 0..3 * wire::ROW + HINTS {
        assert!(compact::admit(&public, &payload[..n]).is_none());
    }
    assert!(compact::admit(&public, &payload[..3 * wire::ROW + HINTS]).is_some());
    let mut duplicate = payload.clone();
    duplicate.copy_within(32..64, 2 * wire::ROW + 32);
    assert!(compact::admit(&public, &duplicate).is_none());
    let mut zero = payload;
    zero[24..32].fill(0);
    assert!(compact::admit(&public, &zero).is_none());
}
#[test]
fn capacity_and_full_u64_max_without_signature_authority() {
    let b = synthetic(1024);
    let st = wire::encode(&b.statement().unwrap());
    let mut data = Vec::new();
    for row in &b.rows {
        data.extend(row.member().unwrap().wire());
    }
    data.extend(vec![0; wire::HINT * 1024]);
    assert_eq!(data.len(), 212_992);
    assert_eq!(compact::prefix_len(&st, &data), 212_992);
    assert!(b.check().is_err());
    let raw = bincode::serialize(&b).unwrap();
    assert_eq!(raw.len(), 5_149_910);
    assert_eq!(Batch::parse(&raw).unwrap(), b);
    data.resize(1 << 20, 0);
    assert!(compact::admit(&st, &data).is_some());
    data.push(0);
    assert!(compact::admit(&st, &data).is_none());
}

#[test]
fn strict_witness_codec_and_validation() {
    let b = pair();
    let st = b.check().unwrap();
    let raw = bincode::serialize(&b).unwrap();
    assert_eq!(Batch::parse(&raw).unwrap(), b);
    assert_eq!(
        wire::encode(&st).as_slice(),
        bincode::serialize(&st).unwrap()
    );
    for i in [
        0,
        205,
        206,
        213,
        214,
        221,
        222,
        245,
        253,
        254,
        285,
        286,
        287,
        294,
        295,
        raw.len() - 1,
    ] {
        assert!(Batch::parse(&raw[..i]).is_err());
    }
    for i in [206, 213, 214, 221, 286, 287, 294] {
        let mut x = raw.clone();
        x[i] ^= 0xff;
        assert!(Batch::parse(&x).is_err());
    }
    let mut sig = b.clone();
    sig.rows
        .iter_mut()
        .find_map(|r| r.signature.as_mut())
        .unwrap()[0] ^= 1;
    assert!(sig.check().is_err());
    assert!(v5::prove(&sig, None).is_err());
    let mut longer = raw;
    longer.push(1);
    assert!(Batch::parse(&longer).is_err());
}

#[test]
fn flat_and_parent_consume_the_exact_submitted_bytes() {
    let first = pair();
    let mut second = first.clone();
    second.rows[0].stake += 100;
    let (a, p) = v5::prove(&first, None).unwrap();
    let (b, q) = v5::prove(&second, None).unwrap();
    let (aw, bw) = (wire::encode(&a), wire::encode(&b));
    assert_ne!(a.roster, b.roster);
    let check = |x: &[u8], y: &[u8], z: &[u8], w: &[u8]| {
        compact::check_children::<v5::Native>(5, 1, &[1, 1, 0, 0], x, y, z, w)
    };
    assert!(check(&aw, &p, &bw, &q));
    assert!(check(&bw, &q, &aw, &p));
    assert!(check(&aw, &p, &aw, &p));
    assert!(!check(&aw, &q, &bw, &p));
    assert!(!check(&aw, &p, &bw, &q[1..]));
    assert!(!check(&aw, &p[..p.len() - 1], &bw, &q));
    assert!(!compact::check_children::<v5::Native>(
        4,
        1,
        &[1, 1, 0, 0],
        &aw,
        &p,
        &bw,
        &q
    ));
    assert!(v5::verify_for(&aw, true, &aw, &p));
    assert!(!v5::verify_for(&bw, false, &aw, &p));
    let mut expected = aw;
    expected[78..206].fill(0);
    assert!(v5::verify_for(&expected, false, &aw, &p));
    assert!(!v5::verify_for(&expected, true, &aw, &p));
    // Each field of the first row, the second row's key, then the first
    // signer's P, salt, digest and three roots, and the second signer's hint.
    let fields = [12, 36, 43, 44, 76, 140, 172, 204, 236, 252, 268, 283, 284, 427];
    for i in (0..12).chain(fields).chain([p.len() / 2, p.len() - 1]) {
        let mut bad = p.clone();
        bad[i] ^= 1;
        assert!(!v5::verify(&aw, &bad));
    }
    for i in [0, 32, 64, 75, 76, 78, 205, 206, 237] {
        let mut other = aw;
        other[i] ^= 1;
        assert!(!v5::verify(&other, &p));
    }
    let statements = [a.clone(), b.clone(), a.clone()];
    let plan = merge::Plan::new(&statements).unwrap();
    let mut suffix = p.clone();
    suffix.push(0);
    assert!(!v5::verify(&aw, &suffix));
    assert!(plan.prove(&statements, &[&p, &q, &suffix]).is_err());
    let parent = plan.prove(&statements, &[&p, &q, &p]).unwrap();
    let pins = [
        (aw.as_slice(), true),
        (bw.as_slice(), true),
        (aw.as_slice(), true),
    ];
    plan.verify_for(&pins, &statements, &parent).unwrap();
    assert!(plan.verify_for(&pins[..2], &statements, &parent).is_err());
    assert!(
        plan.verify_for(&[pins[0]; 3], &statements, &parent)
            .is_err()
    );
    assert!(
        plan.verify(&[b.clone(), a.clone(), a.clone()], &parent)
            .is_err()
    );
    assert!(merge::Plan::new(&[a.clone()]).is_err());
    assert!(merge::Plan::new(&vec![a.clone(); 9]).is_err());
    let mut old = parent.clone();
    old[7] = b'3';
    assert!(plan.verify(&statements, &old).is_err());
    let mut start = merge::HEADER;
    for packet in [&p, &q, &p] {
        let len = u32::from_le_bytes(parent[start..start + 4].try_into().unwrap()) as usize;
        let body = start + 4;
        assert_eq!(&parent[body..body + len], &packet[12..12 + len]);
        for off in [
            start,
            start + 3,
            body,
            body + 31,
            body + len - 1,
            body + len,
        ] {
            let mut changed = parent.clone();
            changed[off] ^= 1;
            assert!(plan.verify(&statements, &changed).is_err());
        }
        let mut flag = parent.clone();
        flag.insert(start, 1);
        assert!(plan.verify(&statements, &flag).is_err());
        // Two signatures have two non-final rounds.
        start = body + len + 2 * 24;
    }
    assert!(parent.len() - start <= 1 << 20);
    for i in (0..merge::HEADER).chain([start, parent.len() - 1]) {
        let mut changed = parent.clone();
        changed[i] ^= 1;
        assert!(plan.verify(&statements, &changed).is_err());
    }
    assert!(
        plan.verify(&statements, &parent[..parent.len() - 1])
            .is_err()
    );
    let mut extra = parent;
    extra.push(0);
    assert!(plan.verify(&statements, &extra).is_err());
}

#[test]
fn translated_roster_tree_agrees_with_independent_member_tree() {
    use wire::Member;
    let members = (0..1024u64)
        .map(|i| {
            // Differ only in the last eight name bytes, including across
            // sibling boundaries. Exercise both halves of the stake.
            let mut finalizer = [0x45; 32];
            finalizer[24..].copy_from_slice(&(i * 111).to_le_bytes());
            let stake = match i % 4 {
                0 => 1,
                1 => 1u64 << 32,
                2 => u64::MAX,
                _ => (i + 1) * 0x1_0000_0001,
            };
            Member {
                key: [0x45; 24],
                stake,
                finalizer,
            }
        })
        .collect::<Vec<_>>();
    let mut rows = members.iter().flat_map(|m| m.wire()).collect::<Vec<_>>();
    let digest = compact::standard_root;
    for count in [
        1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 129, 255, 256, 257,
        511, 512, 513, 768, 1001, 1023, 1024,
    ] {
        assert_eq!(
            digest(&rows[..count * wire::ROW]),
            wire::roster_digest(&members[..count]).unwrap(),
            "roster length {count}",
        );
    }
    for offset in [0, 1, 24, 32, 63, 65, rows.len() - 1] {
        assert_eq!(digest(&rows[..offset]), [0; 32]);
    }
    let mut oversized = rows.clone();
    let mut extra = members[0];
    extra.finalizer[0] ^= 1;
    oversized.extend_from_slice(&extra.wire());
    assert_eq!(digest(&oversized), [0; 32]);
    let last = rows.len() - wire::ROW;
    rows.copy_within(32..64, last + 32);
    assert_eq!(digest(&rows), [0; 32]);
    rows[last..].copy_from_slice(&members[1023].wire());
    rows[last + 24..last + 32].fill(0);
    assert_eq!(digest(&rows), [0; 32]);
}

#[test]
fn extracted_seed_matches_keyed_hash_across_slices_and_chunks() {
    const CAP: usize = 1 << 20;
    let bytes = (0..=CAP)
        .map(|i| (i * 119 + (i >> 7) + (i >> 15)) as u8)
        .collect::<Vec<_>>();
    let check = |len: usize, first: usize, second: usize, digest| {
        assert_eq!(
            compact::statement_hash(&bytes[..first], &bytes[first..second], &bytes[second..len],),
            digest,
            "input length {len}, boundaries {first}, {second}"
        );
    };
    for len in (0..=130).chain([
        237,
        238,
        239,
        1023,
        1024,
        1025,
        2047,
        2048,
        2049,
        3071,
        3072,
        3073,
        4095,
        4096,
        4097,
        8193,
        65535,
        65536,
        65537,
        238 + (wire::ROW + wire::HINT) * 1024,
        CAP,
    ]) {
        let digest = Some(proof_hash::hash(&proof_hash::STATEMENT, &bytes[..len]));
        for (a, b) in [
            (0, 0),
            (0, len),
            (len, len),
            (1, 63),
            (63, 65),
            (64, 1025),
            (238, 238 + wire::ROW * 1024),
            (1023, 1024),
            (1024, 2049),
            (len / 3, 2 * len / 3),
        ] {
            check(len, a.min(len), b.min(len), digest);
        }
    }
    for (a, b) in [
        (0, 0),
        (0, CAP + 1),
        (CAP + 1, CAP + 1),
        (238, 238 + wire::ROW * 1024),
        (CAP, CAP),
    ] {
        check(CAP + 1, a, b, None);
    }
}

#[test]
fn native_transcript_reads_both_ends_of_one_window() {
    use verifier::{Digest, E, K, Transcript, VerifierError};

    let digest = Digest([0x5a; 32]);
    let scalar = E::new(1, 2, 3);
    let row = [1, 2, 3, 4, 5, 6, 7, 8];
    let root = Digest(proof_hash::leaf(&row));
    let mut proof = digest.0.to_vec();
    proof.extend_from_slice(&scalar.to_bytes());
    proof.extend_from_slice(&row);

    for checked in [true, false] {
        let mut tape = Transcript::new(&proof, digest, root, checked);
        assert_eq!(tape.next_digest(), Ok(digest));
        // Two queries share one row at the back. The scalar stays at the front.
        let rows = tape.merkle(root, 0, &[0, 0], 1, 1).unwrap();
        assert_eq!(rows, vec![vec![K(u64::from_le_bytes(row))]; 2]);
        assert_eq!(tape.path_bytes(), 8);
        assert_eq!(tape.next_digest(), Err(VerifierError::ProofExhausted));
        assert_eq!(tape.next_scalar(), Ok(scalar));
        assert!(tape.finish().is_ok());

        let mut short = Transcript::new(&proof[..39], digest, root, checked);
        assert_eq!(short.next_digest(), Ok(digest));
        assert_eq!(
            short.merkle(root, 0, &[0], 1, 1),
            Err(VerifierError::ProofExhausted)
        );
        assert_eq!(short.path_bytes(), 0);
        assert_eq!(short.finish(), Err(VerifierError::ProofNotConsumed));
    }
}

#[test]
fn native_scalar_preserves_consumption_and_nonce_width() {
    use verifier::{Digest, E, Transcript, VerifierError};

    let seed = Digest([0; 32]);
    let value = E::new(u64::MAX, 2, 3);
    let wire = value.to_bytes();
    for checked in [true, false] {
        for len in 0..24 {
            let mut tape = Transcript::new(&wire[..len], seed, seed, checked);
            assert_eq!(tape.next_scalar(), Err(VerifierError::ProofExhausted));
            assert_eq!(tape.scalars_read(), 0);
            assert_eq!(tape.finish().is_ok(), len % 8 == 0);
        }
        let mut tape = Transcript::new(&wire, seed, seed, checked);
        assert_eq!(tape.next_scalar(), Ok(value));
        assert_eq!(tape.finish().unwrap().scalars, vec![value]);

        let mut tape = Transcript::new(&wire, seed, seed, checked);
        assert_eq!(tape.grind_check(17), Err(VerifierError::GrindingNonce));
        assert_eq!(tape.finish().unwrap().scalars, vec![value]);
    }
}

#[test]
fn native_digest_observes_ordered_halves_across_sponge_rollover() {
    use verifier::{Digest, E, Transcript, VerifierError};

    let iv = Digest([0x41; 32]);
    let public = Digest([0x73; 32]);
    let root = Digest(std::array::from_fn(|i| (i * 113 + 5) as u8));
    let (low, high) = root.halves();
    for checked in [true, false] {
        for len in 0..32 {
            let mut tape = Transcript::new(&root.0[..len], iv, public, checked);
            assert_eq!(tape.next_digest(), Err(VerifierError::ProofExhausted));
            assert_eq!(tape.scalars_read(), 0);
            assert_eq!(tape.finish().is_ok(), len == 0);
        }
        for n in 0..=4 {
            let mut encoded = E::new(1, 2, 3).to_bytes().repeat(n);
            let mut expanded = encoded.clone();
            encoded.extend_from_slice(&root.0);
            expanded.extend_from_slice(&low.to_bytes());
            expanded.extend_from_slice(&high.to_bytes());
            let mut tape = Transcript::new(&encoded, iv, public, checked);
            let mut reference = Transcript::new(&expanded, iv, public, checked);
            assert_eq!(tape.next_scalars(n), reference.next_scalars(n));
            assert_eq!(tape.next_digest(), Ok(root));
            assert_eq!(reference.next_scalars(2), Ok(vec![low, high]));
            assert_eq!(tape.sample(), reference.sample());
            assert_eq!(tape.finish().unwrap(), reference.finish().unwrap());
        }
    }
}

#[test]
fn native_sibling_is_atomic_and_preserves_orientation() {
    use verifier::{Digest, Transcript, VerifierError};

    let iv = Digest([0; 32]);
    let row = 0x1234_5678_9abc_def0_u64.to_le_bytes();
    let leaf = proof_hash::leaf(&row);
    let sibling: [u8; 32] = std::array::from_fn(|i| (i * 71 + 19) as u8);
    for checked in [true, false] {
        for index in [0, 1] {
            let root = Digest(if index == 0 {
                proof_hash::hash_pair(&leaf, &sibling)
            } else {
                proof_hash::hash_pair(&sibling, &leaf)
            });
            for len in 0..=32 {
                let wire = [&sibling[..len], &row].concat();
                let mut tape = Transcript::new(&wire, iv, iv, checked);
                let opened = tape.merkle(root, 1, &[index, index], 1, 1);
                if len < 32 {
                    assert_eq!(opened, Err(VerifierError::ProofExhausted));
                    assert_eq!(tape.path_bytes(), 8);
                    assert_eq!(tape.finish().is_ok(), len == 0);
                } else {
                    assert_eq!(opened.unwrap().len(), 2);
                    assert_eq!(tape.path_bytes(), 40);
                    let mut empty = Transcript::new(&[], iv, iv, checked);
                    assert_eq!(tape.sample(), empty.sample());
                    let read = tape.finish().unwrap();
                    assert!(read.scalars.is_empty());
                    assert_eq!(read.openings[0].len(), 2);
                    for path in &read.openings[0] {
                        assert_eq!(path.leaf_index, index);
                        assert_eq!(path.siblings, vec![sibling]);
                    }
                }
            }
        }
    }
}
