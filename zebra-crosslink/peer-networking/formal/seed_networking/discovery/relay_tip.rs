//! Independent rank predicate for Zebra's local relay decision.
#[path = "../../../../zebra-state/src/new_network/relay_tip.rs"]
mod production;

#[test]
fn selected_reporting_and_lower_rank() {
    let mut cases = 0;
    let mut ignore_origin = 0;
    let mut upper_rank = 0;
    for mut state in 0..8usize.pow(4) {
        let reports = [(); 4].map(|_| {
            let encoded = state % 8;
            state /= 8;
            (encoded >= 4, [0, 2, 3, u32::MAX][encoded % 4])
        });
        let mut elected = Vec::new();
        for selected in [true, false] {
            elected.extend(
                reports
                    .iter()
                    .filter_map(|&(s, h)| (s == selected && h != 0).then_some(h)),
            );
            if !elected.is_empty() {
                break;
            }
        }
        // First reported height at which at least half are at or below it.
        let expected = elected
            .iter()
            .copied()
            .filter(|x| 2 * elected.iter().filter(|&y| y <= x).count() >= elected.len())
            .min()
            .unwrap_or(0);
        let mut sorted: Vec<_> = reports.iter().map(|r| r.1).filter(|h| *h > 0).collect();
        sorted.sort();
        ignore_origin += usize::from(
            expected
                != sorted
                    .get(sorted.len().saturating_sub(1) / 2)
                    .copied()
                    .unwrap_or(0),
        );
        elected.sort();
        upper_rank += usize::from(expected != elected.get(elected.len() / 2).copied().unwrap_or(0));
        for local in [0, 1, u32::MAX - 1, u32::MAX] {
            for catching_up in [false, true] {
                let active = !catching_up && expected.saturating_sub(local) <= 2;
                assert_eq!(
                    production::evaluate(reports.into_iter(), local, catching_up),
                    (expected, active)
                );
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 32768);
    assert!(ignore_origin > 0 && upper_rank > 0);
    // Even empty evidence permits relay. This is no proof of connectivity.
    assert_eq!(
        production::evaluate(std::iter::empty(), 0, false),
        (0, true)
    );
}
