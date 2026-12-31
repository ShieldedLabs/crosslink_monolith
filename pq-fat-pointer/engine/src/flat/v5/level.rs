//! Arithmetic for one round of the v5 reader. The caller supplies the actual
//! count and length from the rate-one verifier query table.

/// Folds, remaining variables, Merkle depth, data words, padded words, last.
pub type Schedule = (usize, usize, usize, usize, usize, bool);

/// Check the arithmetic domain before doing any machine-word arithmetic.
/// These bounds do not authenticate a table row. The caller does the lookup.
pub fn schedule(
    mu: usize,
    lanes: usize,
    index: usize,
    length: usize,
    count: usize,
) -> Option<Schedule> {
    if mu < 18 || mu > 30 {
        return None;
    }
    if lanes == 0 || lanes > 64 {
        return None;
    }
    if length > 6 || index >= length {
        return None;
    }
    if count == 0 || count > 226 {
        return None;
    }
    let consumed = 6 + index * 4;
    if consumed > mu {
        return None;
    }
    let remaining = mu - consumed;
    let depth = remaining + 1 + 3 * index;
    let last = index + 1 == length;
    if index == 0 {
        Some((6, remaining, depth, lanes, 64, last))
    } else {
        Some((4, remaining, depth, 48, 48, last))
    }
}

#[cfg(test)]
mod tests {
    use super::schedule;

    #[test]
    fn arithmetic_boundaries() {
        assert_eq!(schedule(18, 1, 0, 3, 223), Some((6, 12, 13, 1, 64, false)));
        assert_eq!(
            schedule(30, 64, 0, 6, 226),
            Some((6, 24, 25, 64, 64, false))
        );
        assert_eq!(schedule(30, 64, 5, 6, 14), Some((4, 4, 20, 48, 48, true)));
        assert_eq!(schedule(18, 1, 3, 4, 1), Some((4, 0, 10, 48, 48, true)));
        for (mu, lanes, index, length, count) in [
            (17, 64, 0, 3, 223),
            (31, 64, 0, 3, 223),
            (18, 0, 0, 3, 223),
            (18, 65, 0, 3, 223),
            (18, 64, 0, 0, 223),
            (18, 64, 3, 3, 223),
            (18, 64, 0, 7, 223),
            (18, 64, 0, 3, 0),
            (18, 64, 0, 3, 227),
            (18, 64, 4, 5, 1),
            (usize::MAX, 64, 0, 3, 223),
            (18, usize::MAX, 0, 3, 223),
            (18, 64, usize::MAX, 3, 223),
            (18, 64, 0, usize::MAX, 223),
            (18, 64, 0, 3, usize::MAX),
        ] {
            assert_eq!(schedule(mu, lanes, index, length, count), None);
        }
    }
}
