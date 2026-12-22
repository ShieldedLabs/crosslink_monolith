//! Exercise the extracted envelope in isolation. The stand-in backend
//! recognizes two byte strings and an exact suffix, with no cryptography.
use compact::{FULL_LIMIT, FULL_PROFILE, ParentKernel, verify_parent, verify_parent_for};

struct Exact;
const A: [u8; 238] = [17; 238];
const B: [u8; 238] = [31; 238];

impl ParentKernel for Exact {
    fn verify(first: &[u8], second: &[u8], body: &[u8]) -> bool {
        first == A && second == B && body == [5, 17, 63]
    }
}

struct Unreachable;

impl ParentKernel for Unreachable {
    fn verify(_: &[u8], _: &[u8], _: &[u8]) -> bool {
        panic!("invalid framing reached the body verifier")
    }
}

#[test]
fn exact_profile_and_nonempty_bounded_body() {
    assert_eq!(&FULL_PROFILE, b"CLBFULL6\x05\x01\x01\x02");
    let packet = [FULL_PROFILE.as_slice(), &[5, 17, 63]].concat();
    let good = |p: &[u8]| verify_parent::<Exact>(&FULL_PROFILE, &A, &B, p);
    assert!(good(&packet));
    assert!(!verify_parent::<Exact>(&FULL_PROFILE, &B, &A, &packet));
    for end in 0..packet.len() {
        assert!(!good(&packet[..end]));
        if end <= 12 {
            assert!(!verify_parent::<Unreachable>(
                &FULL_PROFILE,
                &A,
                &B,
                &packet[..end]
            ));
        }
    }
    for index in 0..12 {
        let mut wrong = FULL_PROFILE;
        wrong[index] ^= 1;
        let mut changed = packet.clone();
        changed[index] ^= 1;
        for (profile, bytes) in [
            (&wrong, &packet),
            (&wrong, &changed),
            (&FULL_PROFILE, &changed),
        ] {
            assert!(!verify_parent::<Unreachable>(profile, &A, &B, bytes));
        }
    }
    for len in [0, 11, 13, 15] {
        assert!(!verify_parent::<Unreachable>(
            &packet[..len],
            &A,
            &B,
            &packet
        ));
    }
    for n in [0, 1, 237, 239, 476] {
        let wrong = vec![0; n];
        assert!(!verify_parent::<Unreachable>(
            &FULL_PROFILE,
            &wrong,
            &B,
            &packet
        ));
        assert!(!verify_parent::<Unreachable>(
            &FULL_PROFILE,
            &A,
            &wrong,
            &packet
        ));
    }
    let mut trailing = packet;
    trailing.push(0);
    assert!(!good(&trailing));
    struct AtLimit;
    impl ParentKernel for AtLimit {
        fn verify(_: &[u8], _: &[u8], data: &[u8]) -> bool {
            data.len() == 1_048_576 - 12 && data[..3] == [5, 17, 63] && data[data.len() - 1] == 19
        }
    }
    trailing.resize(FULL_LIMIT, 19);
    assert!(verify_parent::<AtLimit>(&FULL_PROFILE, &A, &B, &trailing));
    trailing.push(0);
    assert!(!verify_parent::<Unreachable>(
        &FULL_PROFILE,
        &A,
        &B,
        &trailing
    ));
}

#[test]
fn policies_are_per_child_and_only_mask_expected_bitmap_bytes() {
    let packet = [FULL_PROFILE.as_slice(), &[5, 17, 63]].concat();
    for side in 0..2 {
        for index in 0..238 {
            let mut expected = [A, B];
            expected[side][index] ^= 1;
            let mut submitted = [A, B];
            submitted[side][index] ^= 1;
            for left in [true, false] {
                for right in [true, false] {
                    let permit = (78..206).contains(&index) && ![left, right][side];
                    assert_eq!(
                        verify_parent_for::<Exact>(
                            &FULL_PROFILE,
                            &expected[0],
                            left,
                            &expected[1],
                            right,
                            &A,
                            &B,
                            &packet,
                        ),
                        permit
                    );
                    // Permitting a submitted bitmap still passes its exact bytes to the body.
                    assert!(!verify_parent_for::<Exact>(
                        &FULL_PROFILE,
                        &A,
                        left,
                        &B,
                        right,
                        &submitted[0],
                        &submitted[1],
                        &packet,
                    ));
                }
            }
        }
    }
    for (a, b) in [(&A[..237], &B[..]), (&A[..], &B[..237])] {
        assert!(!verify_parent_for::<Unreachable>(
            &FULL_PROFILE,
            a,
            false,
            b,
            false,
            &A,
            &B,
            &packet,
        ));
    }
}
