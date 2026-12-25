//! Staged, pure admission policy; no live transport integration or defaults.
//!
//! A window admits at most one offered whole message per authenticated session.
//! Each class has disjoint count/byte reservations; either class may borrow slack
//! after both reservation passes. Claims move only when their owner is admitted.
//! Conditional opportunity bound: with a fixed roster of N sessions in a class,
//! a positive reserved count, heads fitting its reserved bytes, and each session
//! visible at least once every G windows, every session is admitted within N*G
//! windows. Oversized or absent heads keep their claims but permit borrowing.
//! This guarantees admission opportunities, not protocol processing or completion.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Session {
    pub identity: u64,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Consensus,
    Ordinary,
}
impl Class {
    fn index(self) -> usize {
        match self {
            Self::Consensus => 0,
            Self::Ordinary => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limit {
    pub count: usize,
    pub bytes: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub global: Limit,
    pub reserved: [Limit; 2],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    IncompatibleMinima,
    DuplicateIdentity,
    UnknownSession,
    DuplicateOffer,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
    pub session: Session,
    pub bytes: usize,
}

#[derive(Clone, Debug)]
pub struct AdmissionPlan {
    policy: Policy,
    roster: BTreeMap<Session, Class>,
    claims: [Option<Session>; 2],
}
impl AdmissionPlan {
    pub fn new(policy: Policy) -> Result<Self, Error> {
        let a = policy.reserved[0];
        let b = policy.reserved[1];
        if a.count
            .checked_add(b.count)
            .map_or(true, |v| v > policy.global.count)
            || a.bytes
                .checked_add(b.bytes)
                .map_or(true, |v| v > policy.global.bytes)
        {
            return Err(Error::IncompatibleMinima);
        }
        Ok(Self {
            policy,
            roster: BTreeMap::new(),
            claims: [None; 2],
        })
    }

    /// Caller supplies only authenticated current sessions. One generation per
    /// identity is allowed. Reconnection invalidates offers from old generations.
    /// Validation is transactional; an invalid roster changes no state.
    pub fn authenticated_roster(&mut self, roster: &[(Session, Class)]) -> Result<(), Error> {
        let mut identities = BTreeSet::new();
        let mut next = BTreeMap::new();
        for &(session, class) in roster {
            if !identities.insert(session.identity) {
                return Err(Error::DuplicateIdentity);
            }
            next.insert(session, class);
        }
        for class in [Class::Consensus, Class::Ordinary] {
            let i = class.index();
            if self.claims[i].and_then(|s| next.get(&s)).copied() != Some(class) {
                self.claims[i] = next.iter().find(|(_, c)| **c == class).map(|(s, _)| *s);
            }
        }
        self.roster = next;
        Ok(())
    }

    pub fn claim(&self, class: Class) -> Option<Session> {
        self.claims[class.index()]
    }

    /// A window is an accounting boundary supplied by the caller. Offers are
    /// snapshots of ready queue heads. No fragmentation or implicit byte charges.
    /// Errors leave claims unchanged. Empty/oversized offers consume no budget.
    pub fn window(&mut self, offers: &[Offer]) -> Result<Vec<Offer>, Error> {
        let mut offered = BTreeMap::new();
        for &offer in offers {
            if !self.roster.contains_key(&offer.session) {
                return Err(Error::UnknownSession);
            }
            if offered.insert(offer.session, offer).is_some() {
                return Err(Error::DuplicateOffer);
            }
        }
        let mut admitted = Vec::new();
        let mut remaining = self.policy.global;
        for class in [Class::Consensus, Class::Ordinary] {
            let mut budget = self.policy.reserved[class.index()];
            self.pass(class, &offered, &mut admitted, &mut budget, &mut remaining);
        }
        // A shared pass borrows capacity only after both protected passes.
        for class in [Class::Consensus, Class::Ordinary] {
            let mut budget = remaining;
            self.pass(class, &offered, &mut admitted, &mut budget, &mut remaining);
        }
        Ok(admitted)
    }

    fn pass(
        &mut self,
        class: Class,
        offers: &BTreeMap<Session, Offer>,
        admitted: &mut Vec<Offer>,
        budget: &mut Limit,
        global: &mut Limit,
    ) {
        let members: Vec<_> = self
            .roster
            .iter()
            .filter(|(_, c)| **c == class)
            .map(|(s, _)| *s)
            .collect();
        if members.is_empty() {
            return;
        }
        let owner = self.claims[class.index()].expect("nonempty authenticated class has a claim");
        let start = members.iter().position(|s| *s == owner).unwrap();
        for offset in 0..members.len() {
            let pos = (start + offset) % members.len();
            let session = members[pos];
            if admitted.iter().any(|o| o.session == session) {
                continue;
            }
            if let Some(&offer) = offers.get(&session) {
                if offer.bytes == 0
                    || budget.count == 0
                    || global.count == 0
                    || offer.bytes > budget.bytes
                    || offer.bytes > global.bytes
                {
                    continue;
                }
                budget.count -= 1;
                budget.bytes -= offer.bytes;
                global.count -= 1;
                global.bytes -= offer.bytes;
                admitted.push(offer);
                if self.claims[class.index()] == Some(session) {
                    self.claims[class.index()] = Some(members[(pos + 1) % members.len()]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(identity: u64) -> Session {
        Session {
            identity,
            generation: 0,
        }
    }
    fn limit(count: usize, bytes: usize) -> Limit {
        Limit { count, bytes }
    }
    fn plan() -> AdmissionPlan {
        let mut p = AdmissionPlan::new(Policy {
            global: limit(1, 3),
            reserved: [limit(1, 3), limit(0, 0)],
        })
        .unwrap();
        p.authenticated_roster(&[(s(0), Class::Consensus), (s(1), Class::Consensus)])
            .unwrap();
        p
    }
    fn offers(mask: usize) -> Vec<Offer> {
        (0..2)
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| Offer {
                session: s(i),
                bytes: 3,
            })
            .collect()
    }

    // Independent two-peer relation from AdmissionWindows: there is one whole
    // slot and an absent claimant retains ownership while the other borrows it.
    fn relation(owner: usize, visible: usize) -> (Option<usize>, usize) {
        let winner = match (visible & (1 << owner) != 0, visible) {
            (true, _) => Some(owner),
            (false, 0) => None,
            (false, _) => Some(1 - owner),
        };
        (
            winner,
            if winner == Some(owner) {
                1 - owner
            } else {
                owner
            },
        )
    }
    #[test]
    fn exhaustive_differential_schedules_and_bounded_opportunities() {
        let mut bounded = 0;
        let mut admissions = 0;
        for encoded in 0..4usize.pow(8) {
            let mut p = plan();
            let mut schedule = encoded;
            let mut owner = 0;
            let mut missed = [0; 2];
            let mut waiting = [0; 2];
            let mut ring_bound = true;
            for _ in 0..8 {
                let visible = schedule % 4;
                schedule /= 4;
                let (winner, next) = relation(owner, visible);
                let actual = p.window(&offers(visible)).unwrap();
                assert_eq!(actual.first().map(|o| o.session.identity as usize), winner);
                assert_eq!(p.claim(Class::Consensus), Some(s(next as u64)));
                owner = next;
                admissions += actual.len();
                for peer in 0..2 {
                    missed[peer] = if visible & (1 << peer) != 0 {
                        0
                    } else {
                        missed[peer] + 1
                    };
                    ring_bound &= missed[peer] < 2;
                    waiting[peer] = if winner == Some(peer) {
                        0
                    } else {
                        waiting[peer] + 1
                    };
                    if ring_bound {
                        assert!(waiting[peer] < 4);
                    }
                }
            }
            if ring_bound {
                bounded += 1;
            }
        }
        assert!(bounded > 100);
        assert!(admissions > 100_000);
    }

    #[test]
    fn negative_controls_expose_unfair_and_clock_schedulers() {
        // An always-first scheduler violates the bound even with full visibility.
        let unfair_wait = (0..4).filter(|_| relation(0, 3).0 != Some(1)).count();
        assert_eq!(unfair_wait, 4);
        // Alternating clock claims miss peer 1 forever on this bounded ring.
        let mut clock_owner = 0;
        let mut sticky_owner = 0;
        let mut sticky_one = 0;
        for tick in 0..8 {
            let visible = if tick % 2 == 0 { 3 } else { 1 };
            assert_ne!(relation(clock_owner, visible).0, Some(1));
            let (winner, next) = relation(sticky_owner, visible);
            sticky_one += usize::from(winner == Some(1));
            sticky_owner = next;
            clock_owner = 1 - clock_owner;
        }
        assert!(sticky_one > 0);
        // Removing bounded visibility also removes the opportunity bound.
        let mut p = plan();
        for _ in 0..8 {
            assert_eq!(p.window(&offers(1)).unwrap()[0].session, s(0));
        }
        assert_eq!(p.claim(Class::Consensus), Some(s(1)));
    }

    #[test]
    fn whole_messages_reservations_slack_and_caps() {
        for a in 0..8 {
            for b in 0..8 {
                for c in 0..8 {
                    let mut p = AdmissionPlan::new(Policy {
                        global: limit(3, 9),
                        reserved: [limit(1, 3), limit(1, 3)],
                    })
                    .unwrap();
                    p.authenticated_roster(&[
                        (s(0), Class::Consensus),
                        (s(1), Class::Ordinary),
                        (s(2), Class::Ordinary),
                    ])
                    .unwrap();
                    let output = p
                        .window(&[
                            Offer {
                                session: s(0),
                                bytes: a,
                            },
                            Offer {
                                session: s(1),
                                bytes: b,
                            },
                            Offer {
                                session: s(2),
                                bytes: c,
                            },
                        ])
                        .unwrap();
                    assert!(output.len() <= 3);
                    assert!(output.iter().map(|o| o.bytes).sum::<usize>() <= 9);
                    assert!(output.iter().all(|o| o.bytes > 0));
                    if (1..=3).contains(&a) {
                        assert!(output.iter().any(|o| o.session == s(0)));
                    }
                    if (1..=3).contains(&b) {
                        assert!(output.iter().any(|o| o.session == s(1)));
                    }
                }
            }
        }
        let mut p = AdmissionPlan::new(Policy {
            global: limit(2, 9),
            reserved: [limit(1, 3), limit(1, 3)],
        })
        .unwrap();
        p.authenticated_roster(&[(s(0), Class::Consensus), (s(1), Class::Ordinary)])
            .unwrap();
        assert_eq!(
            p.window(&[Offer {
                session: s(1),
                bytes: 8
            }])
            .unwrap()
            .len(),
            1
        );
        assert_eq!(p.claim(Class::Consensus), Some(s(0)));
    }

    #[test]
    fn oversized_claim_and_session_generation_are_preserved() {
        let mut p = plan();
        assert!(
            p.window(&[Offer {
                session: s(0),
                bytes: 0
            }])
            .unwrap()
            .is_empty()
        );
        assert_eq!(p.claim(Class::Consensus), Some(s(0)));
        assert_eq!(
            p.window(&[
                Offer {
                    session: s(0),
                    bytes: 4
                },
                Offer {
                    session: s(1),
                    bytes: 2
                }
            ])
            .unwrap()[0]
                .session,
            s(1)
        );
        assert_eq!(p.claim(Class::Consensus), Some(s(0)));
        assert_eq!(p.window(&offers(3)).unwrap()[0].session, s(0));
        let newer = Session {
            identity: 1,
            generation: 1,
        };
        p.authenticated_roster(&[(s(0), Class::Consensus), (newer, Class::Consensus)])
            .unwrap();
        let before = p.claim(Class::Consensus);
        assert_eq!(p.window(&offers(2)), Err(Error::UnknownSession));
        assert_eq!(p.claim(Class::Consensus), before);
        assert_eq!(
            p.authenticated_roster(&[(s(1), Class::Ordinary), (newer, Class::Consensus)]),
            Err(Error::DuplicateIdentity)
        );
        assert_eq!(p.claim(Class::Consensus), before);
    }

    #[test]
    fn invalid_minima_and_duplicate_offers_are_transactional() {
        assert!(matches!(
            AdmissionPlan::new(Policy {
                global: limit(1, 1),
                reserved: [limit(usize::MAX, 1), limit(1, 1)]
            }),
            Err(Error::IncompatibleMinima)
        ));
        let mut p = plan();
        let before = p.claim(Class::Consensus);
        assert_eq!(
            p.window(
                &[Offer {
                    session: s(0),
                    bytes: 1
                }; 2]
            ),
            Err(Error::DuplicateOffer)
        );
        assert_eq!(p.claim(Class::Consensus), before);
    }
}
