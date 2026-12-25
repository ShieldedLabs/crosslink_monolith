//! Finite decision relation for one direction, in oldest-first order.
//! Group labels denote public prefixes. Roles 0/1/2 mean ordinary/next/current.
//! No transport types or production predicates enter the specification.

#[derive(Clone, Copy, Debug)]
pub struct Seat {
    pub group: usize,
    pub role: usize,
    pub operator: bool,
    pub eligible: bool, // connected and grace elapsed
}

#[derive(Debug, PartialEq)]
pub enum Room {
    Free,
    Replace(usize),
    Refuse,
}

pub fn protected(live: &[Seat], capacity: usize, i: usize) -> bool {
    let ahead = live
        .iter()
        .enumerate()
        .filter(|&(j, p)| p.role > live[i].role || (p.role == live[i].role && j < i))
        .count();
    live[i].operator || (live[i].role > 0 && 2 * ahead < capacity)
}

// Fresh candidate in group zero. Its role is address knowledge, not session proof.
pub fn room(live: &[Seat], capacity: usize, inbound: bool, role: usize, operator: bool) -> Room {
    let ordinary = role == 0 && !operator;
    let exposed = |i| !protected(live, capacity, i);
    let size = |group| {
        (0..live.len())
            .filter(|&i| exposed(i) && live[i].group == group)
            .count()
            + usize::from(group == 0)
    };
    let local = inbound && ordinary && 8 * (size(0) - 1) >= capacity;
    if !local && live.len() < capacity {
        return Room::Free;
    }
    let competes = |i: usize| {
        exposed(i)
            && (!local || live[i].group == 0)
            && (inbound || operator || live[i].role < role)
            && (ordinary || live[i].eligible)
    };
    // Dominance formulation: no better tier/group can compete, even if
    // still in grace for an ordinary arrival. Resolve ties among eligible seats.
    for i in (0..live.len()).rev() {
        if competes(i)
            && live[i].eligible
            && !(0..live.len()).any(|j| {
                competes(j)
                    && (live[j].role < live[i].role
                        || (live[j].role == live[i].role
                            && size(live[j].group) > size(live[i].group)))
            })
        {
            return Room::Replace(i);
        }
    }
    Room::Refuse
}

// One distinct pending dial, encoded as (same prefix, known finalizer, configured).
pub fn dial(
    live: &[Seat],
    capacity: usize,
    pending_limit: usize,
    pending: (bool, bool, bool),
    finalizer: bool,
    operator: bool,
) -> bool {
    if pending_limit <= 1 {
        return false;
    }
    if finalizer {
        return 2 * (live.iter().filter(|p| p.role > 0).count() + usize::from(pending.1))
            < capacity;
    }
    let occupied = live.len() + usize::from(!pending.1);
    let prefix = (0..live.len())
        .filter(|&i| live[i].group == 0 && !protected(live, capacity, i))
        .count()
        + usize::from(pending == (true, false, false));
    occupied < capacity && (operator || 8 * prefix < capacity)
}

/// Same resource accounting as Capacity.lean. The retained cohort includes
/// one ordinary outbound, one live finalizer and one ordinary pending dial.
/// A pending advertised finalizer uses global pending room but is not counted
/// by the ordinary outbound admission predicate.
#[derive(Clone, Copy, Debug)]
pub struct Capacity {
    pub pending_limit: usize,
    pub outbound_limit: usize,
    pub pending_finalizers: usize,
    pub borrowed_pending: usize,
    pub borrowed_live: usize,
}

impl Capacity {
    pub fn fits(self, grants: usize, cancelled: usize, closed: usize) -> bool {
        let remaining = self.borrowed_pending - cancelled;
        1 + self.pending_finalizers + remaining + grants <= self.pending_limit
            && 3 + remaining + (self.borrowed_live - closed) + grants <= self.outbound_limit
    }

    pub fn plan(self, grants: usize) -> Option<(usize, usize)> {
        // Search feasible outcomes independently of the max-deficit formula.
        (0..=self.borrowed_pending)
            .flat_map(|x| (0..=self.borrowed_live).map(move |y| (x, y)))
            .filter(|&(x, y)| self.fits(grants, x, y))
            .min_by_key(|&(x, y)| (x + y, y))
    }
}

/// Project independent directional budgets while preserving admission order.
#[derive(Clone, Copy, Debug)]
pub struct DirectedSeat {
    pub seat: Seat,
    pub inbound: bool,
}

pub fn directional_room(
    live: &[DirectedSeat],
    capacity: usize,
    inbound: bool,
    group: usize,
    operator: bool,
) -> Room {
    let indices: Vec<_> = (0..live.len())
        .filter(|&i| live[i].inbound == inbound)
        .collect();
    let projected: Vec<_> = indices
        .iter()
        .map(|&i| {
            let mut seat = live[i].seat;
            seat.group = if seat.group == group {
                0
            } else {
                seat.group + 1
            };
            seat
        })
        .collect();
    match room(&projected, capacity, inbound, 0, operator) {
        Room::Replace(i) => Room::Replace(indices[i]),
        decision => decision,
    }
}
