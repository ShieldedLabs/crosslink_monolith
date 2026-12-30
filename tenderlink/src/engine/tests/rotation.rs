//! P-083's fixed-roster turns, and the weighted draw behind them, at the production proposer API.
//! Every run draws fresh rosters; `CROSSLINK_FUZZ_SEED` replays one.
use super::*;
use rand::{Rng, SeedableRng, rngs::StdRng, seq::SliceRandom};

fn seeded() -> StdRng {
    let seed: u64 = std::env::var("CROSSLINK_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| rand::rng().random());
    eprintln!("CROSSLINK_FUZZ_SEED={seed}");
    StdRng::seed_from_u64(seed)
}

/// `hash * left / 2^128` by shifting and adding, one bit of `left` at a time.
fn long_multiply(hash: u128, left: u64) -> u64 {
    let (mut high, mut low) = (0u64, 0u128);
    for bit in (0..64).rev() {
        high = high << 1 | (low >> 127) as u64;
        low <<= 1;
        if left >> bit & 1 == 1 {
            let (sum, carry) = low.overflowing_add(hash);
            low = sum;
            high += u64::from(carry);
        }
    }
    high
}

/// The order of the seats at `height`, drawn the long way.
fn drawn_order(domain: Id, members: &[Member], height: u64) -> Vec<usize> {
    let mut left: Vec<usize> = (0..members.len()).collect();
    left.sort_by_key(|&i| members[i].identity);
    (0..members.len() as u64)
        .map(|k| {
            let draw = [&b"tenderlink/proposer/v1"[..], &domain, &height.to_le_bytes(), &k.to_le_bytes()].concat();
            let hash = u128::from_le_bytes(blake3::hash(&draw).as_bytes()[..16].try_into().unwrap());
            let point = long_multiply(hash, left.iter().map(|&i| members[i].weight).sum());
            let mut end = 0;
            let at = left
                .iter()
                .position(|&i| {
                    end += members[i].weight;
                    point < end
                })
                .unwrap();
            left.remove(at)
        })
        .collect()
}

fn random_height(rng: &mut StdRng) -> u64 {
    match rng.random_range(0..4) {
        0 => rng.random_range(0..8),
        1 => u64::MAX - rng.random_range(0..8),
        _ => rng.random(),
    }
}

/// Weights whose total the engine accepts, up to the largest it does.
fn random_weights(rng: &mut StdRng, n: usize) -> Vec<u64> {
    let most = u64::MAX / 3 / n as u64;
    match rng.random_range(0..5) {
        0 => vec![1; n],
        1 => vec![rng.random_range(1..=most); n],
        2 => vec![most; n],
        // One seat holds all but a unit each of the most the engine accepts.
        3 => {
            let mut weights = vec![1; n];
            weights[rng.random_range(0..n)] = u64::MAX / 3 - (n as u64 - 1);
            weights
        }
        _ => (0..n).map(|_| (rng.random::<u64>() >> rng.random_range(0..64)).clamp(1, most)).collect(),
    }
}

fn roster(rng: &mut StdRng, weights: &[u64]) -> Vec<Member> {
    weights
        .iter()
        .map(|&weight| {
            let key = SigningKey::from(rng.random::<[u8; 32]>());
            Member::single_ed25519(VerificationKeyBytes::from(&key).into(), weight)
        })
        .collect()
}

fn with_members(domain: Id, members: Vec<Member>) -> Config {
    Config::new(domain, members, 1024, 10, config([1; 4]).timeouts()).unwrap()
}

#[test]
fn a_draw_scales_by_the_whole_128_bit_hash() {
    let mut rng = seeded();
    for _ in 0..200_000 {
        let hash = match rng.random_range(0..8) {
            0 => u128::MAX - u128::from(rng.random::<u8>()),
            1 => u128::from(rng.random::<u64>()),
            2 => u128::from(rng.random::<u64>()) << 64 | u128::from(u64::MAX),
            _ => rng.random(),
        };
        let left = match rng.random_range(0..5) {
            0 => 1,
            1 => u64::MAX - u64::from(rng.random::<u8>()),
            2 => u64::MAX / 3 - u64::from(rng.random::<u8>()),
            _ => (rng.random::<u64>() >> rng.random_range(0..64)).max(1),
        };
        let point = scale_draw(hash, left);
        assert_eq!(point, long_multiply(hash, left), "hash {hash:#x}, left {left}");
        assert!(point < left, "hash {hash:#x}, left {left}");
    }
}

#[test]
fn any_n_rounds_give_every_seat_one_turn_and_round_0_follows_weight() {
    let mut rng = seeded();
    for case in 0..200 {
        let n = if rng.random_bool(0.2) { rng.random_range(1..=100) } else { rng.random_range(1..=12) };
        let weights = random_weights(&mut rng, n);
        let domain: Id = rng.random();
        let members = roster(&mut rng, &weights);
        let c = with_members(domain, members.clone());
        let mut shuffled = members.clone();
        shuffled.shuffle(&mut rng);
        let reordered = with_members(domain, shuffled);

        for _ in 0..8 {
            let height = random_height(&mut rng);
            let order = drawn_order(domain, &members, height);
            let last = u64::MAX - n as u64 + 1;
            let start = match rng.random_range(0..4) {
                0 => 0,
                1 => last,
                2 => rng.random_range(0..4 * n as u64),
                _ => rng.random_range(0..=last),
            };
            let at = format!("case {case}, height {height}, start {start}, weights {weights:?}");
            let mut turns = vec![0; n];
            for round in (0..n as u64).map(|offset| start + offset) {
                let seat = c.proposer(BftHeight64(height), round);
                assert_eq!(seat, order[(round % n as u64) as usize], "{at}, round {round}");
                let same = reordered.proposer(BftHeight64(height), round);
                assert_eq!(reordered.members[same].identity, members[seat].identity, "{at}, round {round}: the roster's order moved the draw");
                turns[seat] += 1;
            }
            assert_eq!(turns, vec![1; n], "{at}");
        }

        let heights = 1000;
        let mut first = vec![0u64; n];
        for _ in 0..heights {
            first[c.proposer(BftHeight64(rng.random()), 0)] += 1;
        }
        for (seat, &count) in first.iter().enumerate() {
            let share = weights[seat] as f64 / c.total_weight() as f64;
            let expected = heights as f64 * share;
            // Six standard deviations, and room for the skew of a small share.
            let slack = 6.0 * (expected * (1.0 - share)).max(0.0).sqrt() + 12.0;
            assert!((count as f64 - expected).abs() <= slack, "case {case}: seat {seat} proposed {count} of {heights}, expected {expected}; weights {weights:?}");
        }
    }
}

/// A proposer that could redraw the next height by moving weights a unit would take the snapshot
/// that gives it the turn. Near-equal seats swap places in the roster at such a change.
#[test]
fn a_unit_of_weight_does_not_redraw_a_height() {
    let mut rng = seeded();
    for _ in 0..200 {
        let n = rng.random_range(2..=12);
        let base = rng.random_range(1u64 << 48..1 << 56);
        let weights: Vec<u64> = (0..n).map(|_| base + rng.random_range(0..3)).collect();
        let domain: Id = rng.random();
        let mut members = roster(&mut rng, &weights);
        let turns = |members: &[Member], height: u64| -> Vec<Id> {
            let mut members = members.to_vec();
            members.sort_by_key(|m| std::cmp::Reverse((m.weight, m.identity)));
            let c = with_members(domain, members);
            (0..n as u64).map(|round| c.members[c.proposer(BftHeight64(height), round)].identity).collect()
        };
        let height = random_height(&mut rng);
        let before = turns(&members, height);
        members[rng.random_range(0..n)].weight += rng.random_range(1..4);
        assert_eq!(before, turns(&members, height), "height {height}, weights {weights:?}");
    }
}
