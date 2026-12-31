//! Finite post-state relation for two peers and two classes at the runtime
//! carry boundary. Recompute counts and bytes from complete FIFO contents.
//! Candidate effects are ordered by preference. No partial eviction.

pub type Queues = [[Vec<usize>; 2]; 2];
pub type Limit = [usize; 2]; // count, bytes

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Append,
    Reclaim(usize, usize),
    Reject,
}

fn usage(q: &Queues, peer: Option<usize>, class: Option<usize>) -> Limit {
    let mut out = [0, 0];
    for (i, row) in q.iter().enumerate() {
        for (c, fifo) in row.iter().enumerate() {
            if peer.is_none_or(|p| p == i) && class.is_none_or(|k| k == c) {
                out[0] += fifo.len();
                out[1] += fifo.iter().sum::<usize>();
            }
        }
    }
    out
}

pub struct Offer {
    pub class: usize,
    pub bytes: usize,
    pub status: bool,
    pub members: [bool; 2],
    pub global: Limit,
    pub per_peer: Limit,
    pub cursor: usize,
}

impl Offer {
    /// Peer zero receives the offer. Indexed by scope (global, recipient)
    /// and resource (count, bytes).
    fn violations(&self, q: &Queues) -> [[bool; 2]; 2] {
        let within = |scope, limit: Limit| {
            let u = usage(q, scope, None);
            [u[0] > limit[0], u[1] > limit[1]]
        };
        [within(None, self.global), within(Some(0), self.per_peer)]
    }

    pub fn decide(&self, before: &Queues) -> (Decision, Queues) {
        let mut appended = before.clone();
        appended[0][self.class].push(self.bytes);
        let [global, local] = self.violations(&appended);
        let fits = [[false; 2]; 2];
        if [global, local] == fits {
            return (Decision::Append, appended);
        }
        for class in [1 - self.class, self.class] {
            for donor in [self.cursor, 1 - self.cursor] {
                if before[donor][class].is_empty() {
                    continue;
                }
                let mut after = appended.clone();
                after[donor][class].pop();
                if self.violations(&after) != fits {
                    continue;
                }
                if class == self.class {
                    if !(self.status
                        && self.members[0]
                        && !self.members[donor]
                        && usage(before, Some(0), None)[0] == 0)
                    {
                        continue;
                    }
                } else {
                    // Twice the retained quantity must reach the cap, with
                    // the odd unit assigned to control (class zero).
                    let total = usage(&after, None, Some(class));
                    let own = usage(&after, Some(donor), Some(class));
                    if (0..2).any(|r| {
                        (global[r] && 2 * total[r] + class < self.global[r])
                            || ((global[r] || (donor == 0 && local[r]))
                                && 2 * own[r] + class < self.per_peer[r])
                    }) {
                        continue;
                    }
                }
                return (Decision::Reclaim(donor, class), after);
            }
        }
        (Decision::Reject, before.clone())
    }
}
