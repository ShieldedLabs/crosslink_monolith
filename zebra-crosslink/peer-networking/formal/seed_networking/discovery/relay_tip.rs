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

#[path = "../../../../zebra-state/src/new_network/block_observation.rs"]
mod block_observation;

#[test]
fn only_matching_recent_commits_count() {
    use block_observation::{fresh, Request};
    use std::time::{Duration, Instant};
    let start = Instant::now();
    let window = Duration::from_secs(20);
    let mut outcomes = [0; 2];
    // A zero label means absence. All three nonzero labels must agree.
    for code in 0..27 {
        let labels = [code % 3, code / 3 % 3, code / 9];
        let [begin, received, end] = labels.map(|i| (i != 0).then_some([i; 64]));
        for flags in 0..16 {
            for age in [0, 1, 19_999, 20_000, 20_001] {
                let mut latest = None;
                let stamp = Request::start(start, begin, flags & 1 != 0, flags & 2 != 0);
                if let Some(completed) = stamp.and_then(|r| r.completed(received?)) {
                    completed.committed(end, flags & 4 != 0, flags & 8 == 0, &mut latest);
                }
                let valid = matches!(labels, [1, 1, 1] | [2, 2, 2]) && flags == 0;
                assert_eq!(latest.is_some(), valid);
                let actual = fresh(latest, start + Duration::from_millis(age), window);
                assert_eq!(actual, valid && age < 20_000);
                outcomes[usize::from(actual)] += 1;
            }
        }
    }
    assert_eq!(outcomes, [2154, 6]);
    // A late commit cannot replace the time of a more recent request.
    let mut latest = Some(start + window);
    Request::start(start, Some([1; 64]), false, false)
        .unwrap()
        .completed([1; 64])
        .unwrap()
        .committed(Some([1; 64]), false, true, &mut latest);
    assert_eq!(latest, Some(start + window));
    assert!(!fresh(latest, start, window));
}
