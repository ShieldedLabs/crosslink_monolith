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
