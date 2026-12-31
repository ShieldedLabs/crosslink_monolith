//! Local transaction relay gate. Heights are unverified peer reports.
//! A selected origin says nothing about operator independence or freshness.

/// Accept (selected from the recent table, reported height) pairs.
pub(super) fn evaluate(
    reports: impl Iterator<Item = (bool, u32)> + Clone,
    our_tip: u32,
    catching_up: bool,
) -> (u32, bool) {
    const NEAR_TIP: u32 = 2;
    let reported = reports.filter(|&(_, height)| height > 0);
    let any_selected = reported.clone().any(|(selected, _)| selected);
    let mut tips: Vec<_> = reported
        .filter(|&(selected, _)| !any_selected || selected)
        .map(|(_, height)| height)
        .collect();
    let median = if tips.is_empty() {
        0
    } else {
        let middle = (tips.len() - 1) / 2;
        *tips.select_nth_unstable(middle).1
    };
    (
        median,
        !catching_up && our_tip.saturating_add(NEAR_TIP) >= median,
    )
}
