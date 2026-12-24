//! P-083's fixed-roster arithmetic lemma at the production proposer API.
use super::*;

#[test]
fn proposer_rotation_visits_every_seat_once_even_near_u64_limit() {
    let timeouts = config([1; 4]).timeouts();
    for n in 1..=16 {
        let members = (0..n)
            .map(|i| {
                let key = SigningKey::from([i as u8 + 1; 32]);
                Member::single_ed25519(VerificationKeyBytes::from(&key).into(), 1)
            })
            .collect();
        let config = Config::new([42; 32], members, 1024, 10, timeouts).unwrap();
        for height in [0, 1, 15, u64::MAX - 1, u64::MAX] {
            for start in [0, 1, 20, u64::MAX - n as u64 + 1] {
                let mut seats = std::collections::HashSet::new();
                for offset in 0..n {
                    let round = start + offset as u64;
                    let actual = config.proposer(BftHeight64(height), round);
                    let independent =
                        ((u128::from(height) + u128::from(round)) % n as u128) as usize;
                    assert_eq!(
                        actual, independent,
                        "roster {n}, height {height}, round {round}"
                    );
                    assert!(
                        seats.insert(actual),
                        "a seat repeated before every seat had a turn"
                    );
                }
                assert_eq!(seats.len(), n);
            }
        }
    }
}
