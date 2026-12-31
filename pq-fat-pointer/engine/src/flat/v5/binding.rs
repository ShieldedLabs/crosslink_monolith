//! Keep the exact proof suffix for the equation pass. Only a successful
//! walk creates a tape. Reading the equations has to return the same values.
//! The native callbacks supply the parser, transcript and field arithmetic.

pub trait Replay {
    type Values: PartialEq;
    type Statement;
    type Instance;

    fn walk(count: usize, seed: [u8; 32], tail: &[u8]) -> Option<Self::Values>;
    fn decode(statement: &[u8]) -> Option<Self::Statement>;
    fn instance(statement: Self::Statement, rows: &[u8], hints: &[u8]) -> Option<Self::Instance>;
    fn solve(ctx: Self::Instance, tail: &[u8]) -> Option<Self::Values>;
}

pub struct Tape<T> {
    values: T,
    tail: Vec<u8>,
}

#[inline]
pub fn read<K: Replay>(count: usize, seed: [u8; 32], tail: &[u8]) -> Option<Tape<K::Values>> {
    let Some(values) = K::walk(count, seed, tail) else {
        return None;
    };
    Some(Tape {
        values,
        tail: tail.to_vec(),
    })
}

#[inline]
pub fn equations<K: Replay>(st: &[u8], rows: &[u8], hints: &[u8], events: Tape<K::Values>) -> bool {
    let Some(statement) = K::decode(st) else {
        return false;
    };
    let Some(ctx) = K::instance(statement, rows, hints) else {
        return false;
    };
    let Some(values) = K::solve(ctx, &events.tail) else {
        return false;
    };
    values == events.values
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Probe;

    impl Replay for Probe {
        type Values = Vec<u8>;
        type Statement = u8;
        type Instance = u8;

        fn walk(count: usize, seed: [u8; 32], tail: &[u8]) -> Option<Self::Values> {
            assert_eq!(count, 7);
            assert_eq!(seed, [42; 32]);
            (!tail.is_empty()).then(|| tail.to_vec())
        }
        fn decode(st: &[u8]) -> Option<u8> {
            match st {
                [x] => Some(*x),
                _ => None,
            }
        }
        fn instance(x: u8, rows: &[u8], hints: &[u8]) -> Option<u8> {
            (rows == [2] && hints == [3]).then_some(x)
        }
        fn solve(ctx: u8, tail: &[u8]) -> Option<Vec<u8>> {
            match ctx {
                1 => Some(tail.to_vec()),
                2 => Some(tail[1..].to_vec()),
                _ => None,
            }
        }
    }

    #[test]
    fn copies_exact_suffix() {
        let mut tail = [8, 0, 9, 0];
        let stored = read::<Probe>(7, [42; 32], &tail).unwrap();
        tail.fill(1);
        assert_eq!(stored.tail, [8, 0, 9, 0]);
        assert_eq!(stored.values, stored.tail);
        assert!(equations::<Probe>(&[1], &[2], &[3], stored));
        assert!(read::<Probe>(7, [42; 32], &[]).is_none());
    }

    #[test]
    fn rejects_at_each_callback_and_on_unequal_success() {
        let tape = || read::<Probe>(7, [42; 32], &[8, 0, 9, 0]).unwrap();
        assert!(!equations::<Probe>(&[], &[2], &[3], tape()));
        assert!(!equations::<Probe>(&[1], &[], &[3], tape()));
        assert!(!equations::<Probe>(&[1], &[2], &[], tape()));
        assert!(!equations::<Probe>(&[0], &[2], &[3], tape()));
        assert!(!equations::<Probe>(&[2], &[2], &[3], tape()));
    }
}
