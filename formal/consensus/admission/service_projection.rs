//! Isolated test fixture. selection_projection.py inserts the guarded Rust
//! receive cursor/class/pop excerpt from tenderlink/src/engine/runtime.rs.
//! Tokens are already admitted and retained; they are not wire messages.
use std::collections::VecDeque;

#[derive(Default)]
struct ReceiveQueue {
    messages: VecDeque<u8>,
}

impl ReceiveQueue {
    fn pop(&mut self, tail: bool) -> u8 {
        assert!(!tail, "receive service must pop the FIFO head");
        self.messages.pop_front().expect("selected nonempty class")
    }
}

struct Peer {
    pending: [ReceiveQueue; 2],
    next_control: bool,
}

fn peer(nonbulk: &[u8], bulk: &[u8], next_control: bool) -> Peer {
    Peer {
        pending: [
            ReceiveQueue { messages: nonbulk.iter().copied().collect() },
            ReceiveQueue { messages: bulk.iter().copied().collect() },
        ],
        next_control,
    }
}

struct Scheduler {
    peers: Vec<Peer>,
    rx_cursor: usize,
}

impl Scheduler {
    // This models the entry to the already-admitted receive service loop.
    // "completed" stands for cached payload work consuming the same tick budget.
    fn take(&mut self, completed: usize, max_receive_per_tick: usize) -> Vec<(usize, usize, u8)> {
        let mut popped = Vec::new();
        for _ in completed..max_receive_per_tick {
/*__RECEIVE_SELECTION_FROM_RUNTIME__*/
            popped.push((index, class, bytes));
        }
        popped
    }
}

// The expected order below is written out independently, rather than being
// computed by another cursor/class scheduler. 9 identifies the target.
fn busy_fixture(target_class: usize, cursor: usize, p0_control: bool, p1_control: bool) -> Scheduler {
    assert!(target_class < 2);
    let nonbulk = if target_class == 0 { [1, 9] } else { [1, 1] };
    let bulk = if target_class == 1 { [2, 9] } else { [2, 2] };
    Scheduler {
        peers: vec![peer(&nonbulk, &bulk, p0_control), peer(&[3, 3], &[4, 4], p1_control)],
        rx_cursor: cursor,
    }
}

#[test]
fn nonbulk_target_is_eighth_completed_receive_not_seventh() {
    // Both peers/classes remain busy. Start at peer 1; peer 0 prefers bulk,
    // peer 1 prefers nonbulk. This is an explicit worst-case initial schedule.
    let mut s = busy_fixture(0, 1, false, true);
    let expected = [
        (1, 0, 3), (0, 1, 2), (1, 1, 4), (0, 0, 1),
        (1, 0, 3), (0, 1, 2), (1, 1, 4), (0, 0, 9),
    ];
    assert_eq!(s.take(0, 7), expected[..7]);
    assert_eq!(s.peers[0].pending[0].messages.iter().copied().collect::<Vec<_>>(), vec![9]);
    assert_eq!(s.rx_cursor, 0);
    assert!(s.peers[0].next_control);
    assert_eq!(s.take(0, 1), expected[7..]);
    assert_eq!(s.rx_cursor, 1);
    assert!(!s.peers[0].next_control);
}

#[test]
fn bulk_target_is_eighth_completed_receive_not_seventh() {
    // Mirror the requested class with independently listed expected records.
    let mut s = busy_fixture(1, 1, true, false);
    let expected = [
        (1, 1, 4), (0, 0, 1), (1, 0, 3), (0, 1, 2),
        (1, 1, 4), (0, 0, 1), (1, 0, 3), (0, 1, 9),
    ];
    assert_eq!(s.take(0, 7), expected[..7]);
    assert_eq!(s.peers[0].pending[1].messages.iter().copied().collect::<Vec<_>>(), vec![9]);
    assert_eq!(s.rx_cursor, 0);
    assert!(!s.peers[0].next_control);
    assert_eq!(s.take(0, 1), expected[7..]);
    assert_eq!(s.rx_cursor, 1);
    assert!(s.peers[0].next_control);
}

#[test]
fn cached_completions_consume_budget_without_advancing_receive_cursor() {
    let mut s = busy_fixture(0, 1, false, true);
    assert!(s.take(8, 8).is_empty());
    assert_eq!(s.rx_cursor, 1);
    assert_eq!(s.peers[0].pending[0].messages.len(), 2);
    assert_eq!(s.take(1, 8), vec![
        (1, 0, 3), (0, 1, 2), (1, 1, 4), (0, 0, 1),
        (1, 0, 3), (0, 1, 2), (1, 1, 4),
    ]);
    assert_eq!(s.peers[0].pending[0].messages.iter().copied().collect::<Vec<_>>(), vec![9]);
    assert_eq!(s.take(0, 1), vec![(0, 0, 9)]);
}

#[test]
fn empty_classes_fallback_and_empty_peer_skipping() {
    let mut s = Scheduler {
        peers: vec![peer(&[], &[8, 9], true), peer(&[3, 3], &[], false)],
        rx_cursor: 1,
    };
    assert_eq!(s.take(0, 8), vec![(1, 0, 3), (0, 1, 8), (1, 0, 3), (0, 1, 9)]);
    assert_eq!(s.rx_cursor, 1);
    assert!(s.peers[0].next_control);
    assert!(!s.peers[1].next_control);
    assert!(s.take(0, 3).is_empty());
    assert_eq!(s.rx_cursor, 1);

    let mut s = Scheduler {
        peers: vec![peer(&[1, 9], &[], false), peer(&[], &[], true)],
        rx_cursor: 1,
    };
    assert_eq!(s.take(0, 4), vec![(0, 0, 1), (0, 0, 9)]);
    assert_eq!(s.rx_cursor, 1);
    assert!(!s.peers[0].next_control);
}

// Independent progress oracle for the bounded two-peer/two-class experiment:
// while the target remains, peer 0 has a pending record, so its visits in
// the first t turns number at least floor(t/2). Target-class pops among its
// first v visits number at least floor(v/2). Two class pops remove the busy
// head and then its target. No cursor/class selection is implemented here.
#[test]
fn all_initial_choices_and_optional_fifo_refills_keep_eight_turn_bound_tight() {
    let mut eighth_witnesses = [0usize; 2];
    let mut schedules = 0usize;
    for target_class in 0..2 {
        for cursor in 0..2 {
            for p0_control in [false, true] {
                for p1_control in [false, true] {
                    // A bit decides whether one Busy token is appended after
                    // that turn; a class is never allowed to exceed depth two.
                    for mask in 0u16..(1u16 << 8) {
                        let mut s = busy_fixture(target_class, cursor, p0_control, p1_control);
                        let mut trace = Vec::new();
                        let mut first_target = None;
                        for turn in 1..=8 {
                            let step = s.take(0, 1);
                            assert_eq!(step.len(), 1, "missing completed receive at turn {turn}");
                            let (p, c, token) = step[0];
                            trace.push((p, c, token));
                            if token == 9 {
                                assert_eq!((p, c), (0, target_class));
                                assert!(first_target.replace(turn).is_none(), "target popped twice");
                            }
                            if first_target.is_none() {
                                let visits = trace.iter().filter(|&&(peer, _, _)| peer == 0).count();
                                let class_visits = trace.iter().filter(|&&(peer, class, _)|
                                    peer == 0 && class == target_class).count();
                                assert!(visits >= turn / 2, "peer service premise: {trace:?}");
                                assert!(class_visits >= visits / 2,
                                    "class service premise: {trace:?}");
                                assert!(class_visits <= 1, "target still queued: {trace:?}");
                                assert!(s.peers[0].pending[target_class].messages.contains(&9),
                                    "retention premise: {trace:?}");
                            }
                            if (mask & (1 << (turn - 1))) != 0 {
                                let queue = &mut s.peers[p].pending[c].messages;
                                if queue.len() < 2 {
                                    let busy = [[1, 2], [3, 4]][p][c];
                                    queue.push_back(busy);
                                }
                            }
                            assert!(s.peers.iter().all(|peer|
                                peer.pending.iter().all(|queue| queue.messages.len() <= 2)));
                        }
                        let served_at = first_target.expect("target must pop within eight services");
                        assert_eq!(trace.iter().filter(|&&(_, _, token)| token == 9).count(), 1);
                        if served_at == 8 {
                            eighth_witnesses[target_class] += 1;
                        }
                        schedules += 1;
                    }
                }
            }
        }
    }
    assert_eq!(schedules, 2 * 2 * 2 * 2 * (1 << 8));
    assert!(eighth_witnesses.iter().all(|&n| n > 0),
        "seven turns are insufficient for each target class: {eighth_witnesses:?}");
    println!("bounded masks: {schedules}; eighth-turn witnesses [nonbulk, bulk]: {eighth_witnesses:?}");
}
