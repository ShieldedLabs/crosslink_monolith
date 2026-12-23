//! Bounded exploration of the Boolean projection; canonical checks are separate.
mod checks {
    use super::super::refinement_pilot::reference::*;
    use std::collections::{HashSet, VecDeque};
    #[test]
    fn reachable_reference_states_preserve_lock_and_vote() {
        let mut total_states = 0;
        let mut total_edges = 0;
        for mut n in 0..81 {
            let weights = std::array::from_fn(|_| {
                let w = n % 3 + 1;
                n /= 3;
                w
            });
            let mut seen = HashSet::new();
            let mut queue = VecDeque::new();
            for valid in [false, true] {
                let mut initial = State::default();
                initial.step(Input::Proposal(valid), weights, 3);
                if seen.insert(initial.clone()) {
                    queue.push_back(initial);
                }
            }
            while let Some(state) = queue.pop_front() {
                let events = [
                    Input::Proposal(true),
                    Input::Deadline,
                    Input::Vote(0, false),
                    Input::Vote(0, true),
                    Input::Vote(1, false),
                    Input::Vote(1, true),
                    Input::Vote(2, false),
                    Input::Vote(2, true),
                ];
                for event in events {
                    let mut next = state.clone();
                    next.step(event, weights, 3);
                    total_edges += 1;
                    assert_eq!(next.locked, next.precommit == Some(true));
                    if next.locked {
                        assert!(next.certified);
                    }
                    if state.precommit.is_some() {
                        assert_eq!(next.precommit, state.precommit);
                    }
                    if next.certified {
                        let yes: u128 = weights
                            .iter()
                            .zip(next.votes)
                            .filter(|(_, v)| *v == Some(true))
                            .map(|(&w, _)| u128::from(w))
                            .sum();
                        let total: u128 = weights.iter().map(|&w| u128::from(w)).sum();
                        assert!(next.valid && 3 * yes > 2 * total);
                    }
                    if seen.insert(next.clone()) {
                        queue.push_back(next);
                    }
                }
            }
            total_states += seen.len();
        }
        eprintln!("P108 reference exploration: {total_states} states, {total_edges} transitions");
    }
}
