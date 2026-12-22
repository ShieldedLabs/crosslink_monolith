//! Differential checks against Lean's executable predicates. To check the
//! committed vectors against the pinned Lean source run formal/check-agreement.sh.
use pq_statement::{quorum, seat_weight, siblings};

#[test]
fn agrees_with_lean() {
    let mut covered = [[false; 2]; 3];
    let bit = |s: &str| match s {
        "0" => false,
        "1" => true,
        _ => panic!("invalid bit {s:?}"),
    };

    for line in include_str!("../../formal/vectors.tsv").lines() {
        let fields: Vec<_> = line.split('\t').collect();
        match fields.as_slice() {
            ["seat", stake, selected, valid, weight] => {
                let result = seat_weight(stake.parse().unwrap(), bit(selected), bit(valid));
                let expected = (*weight != "-").then(|| weight.parse::<u64>().unwrap());
                assert_eq!(result, expected, "{line}");
                covered[0][usize::from(result.is_some())] = true;
            }
            ["quorum", signed, total, expected] => {
                let result = quorum(signed.parse().unwrap(), total.parse().unwrap());
                assert_eq!(result, bit(expected), "{line}");
                covered[1][usize::from(result)] = true;
            }
            ["siblings", left, right, width, expected] => {
                let result = siblings(
                    left.parse().unwrap(),
                    right.parse().unwrap(),
                    width.parse().unwrap(),
                );
                assert_eq!(result, bit(expected), "{line}");
                covered[2][usize::from(result)] = true;
            }
            _ => panic!("bad Lean vector {line:?}"),
        }
    }

    assert_eq!(
        covered, [[true; 2]; 3],
        "missing positive or negative cases"
    );
}
