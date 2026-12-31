//! A simulated host interleaving around the real core's proposal signer.
//! Opaque native candidate bytes stand for branch A. This is not a Zebra PoW
//! ancestry test and supplies no claim of a contemporaneous Zebra best/fin view.
use super::*;
use std::cell::{Cell, RefCell};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Branch {
    A,
    B,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Observation {
    Constructed(Branch),
    Changed(Branch),
    Signed(Option<VoteKind>, Branch),
    Checked {
        current: Branch,
        used: Branch,
        allowed: bool,
    },
}
struct SimulatedHost {
    out: Out,
    best: Cell<Branch>,
    constructed_at: Option<Branch>,
    switch_before_sign: Cell<bool>,
    frozen_control: bool,
    observed: RefCell<Vec<Observation>>,
}
impl SimulatedHost {
    fn new(switch: bool, frozen_control: bool) -> Self {
        Self {
            out: Out::default(),
            best: Cell::new(Branch::A),
            constructed_at: None,
            switch_before_sign: Cell::new(switch),
            frozen_control,
            observed: RefCell::new(Vec::new()),
        }
    }
    fn construct(&mut self) -> Vec<u8> {
        self.constructed_at = Some(self.best.get());
        self.observed
            .borrow_mut()
            .push(Observation::Constructed(self.best.get()));
        b"objectively-valid-snapshot-on-branch-A".to_vec()
    }
}
impl Sink for SimulatedHost {
    fn with_signing_permit<T>(
        &self,
        kind: Option<VoteKind>,
        sign: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        if kind.is_none() && self.switch_before_sign.replace(false) {
            // Deterministic host scheduling point after the supplied candidate
            // became a durable proposal intent, immediately before real signing.
            self.best.set(Branch::B);
            self.observed
                .borrow_mut()
                .push(Observation::Changed(Branch::B));
        }
        let signed = sign()?;
        self.observed
            .borrow_mut()
            .push(Observation::Signed(kind, self.best.get()));
        Ok(signed)
    }
    fn send(&mut self, target: Target, frame: Frame<'_>) {
        self.out.send(target, frame);
    }
    fn decided(&mut self, height: BftHeight64, proposal: Proposal<'_>, certificate: Group<'_>) {
        self.out.decided(height, proposal, certificate);
    }
    fn votes_for(&mut self, proposal: Proposal<'_>) -> bool {
        assert_eq!(proposal.body, b"objectively-valid-snapshot-on-branch-A");
        let current = self.best.get();
        let used = if self.frozen_control {
            // Deliberately wrong host: reuse the construction-time PoW view.
            self.constructed_at.unwrap()
        } else {
            current
        };
        let allowed = used == Branch::A;
        self.observed.borrow_mut().push(Observation::Checked {
            current,
            used,
            allowed,
        });
        allowed
    }
}

#[test]
fn fresh_proposal_still_signs_after_simulated_best_changes_before_signing() {
    for mode in [Emission::Reference, Emission::Guided] {
        for (switch, frozen_control) in [(false, false), (true, false), (true, true)] {
            let c = config([1; 4]);
            let me = c.proposer(BftHeight64(4), 0);
            let (mut engine, _) = engine(&c, me, 4, 0);
            engine.set_emission(mode);
            let mut host = SimulatedHost::new(switch, frozen_control);
            let candidate = host.construct();
            let value = c.body_id(&candidate);
            // Objective validity is unchanged by this modeled PoW best change.
            engine
                .supply_proposal(
                    engine.proposal_tag().unwrap(),
                    &candidate,
                    Status::Valid,
                    &mut host,
                )
                .unwrap();
            let signed = engine
                .storage()
                .own_header()
                .expect("the current fresh-proposal path still signs");
            assert_eq!(signed.content.id, value);
            assert!(signed.verify(&c));
            assert!(engine.view().unwrap().proposal_published);
            let at_sign = if switch { Branch::B } else { Branch::A };
            let observations = host.observed.borrow();
            assert_eq!(observations[0], Observation::Constructed(Branch::A));
            let signature = observations
                .iter()
                .position(|o| *o == Observation::Signed(None, at_sign))
                .unwrap();
            if switch {
                let change = observations
                    .iter()
                    .position(|o| *o == Observation::Changed(Branch::B))
                    .unwrap();
                assert!(change < signature);
            }
            let check = observations
                .iter()
                .position(|o| matches!(o, Observation::Checked { .. }))
                .unwrap();
            assert!(
                signature < check,
                "the fresh proposal signs before its subjective voting check"
            );
            drop(observations);

            if switch && !frozen_control {
                assert!(
                    engine.own_current(VoteKind::Prevote).is_none(),
                    "fresh subjective view must withhold a value vote"
                );
                assert!(host.observed.borrow().contains(&Observation::Checked {
                    current: Branch::B,
                    used: Branch::B,
                    allowed: false
                }));
                engine.elapse(c.timeouts.propose, &mut host).unwrap();
                assert_eq!(
                    engine.own_current(VoteKind::Prevote).unwrap().content.id,
                    None
                );
            } else {
                assert_eq!(
                    engine.own_current(VoteKind::Prevote).unwrap().content.id,
                    Some(value)
                );
                if frozen_control {
                    assert!(
                        host.observed.borrow().contains(&Observation::Checked {
                            current: Branch::B,
                            used: Branch::A,
                            allowed: true
                        }),
                        "negative control must expose a stale-view value vote"
                    );
                }
            }
        }
    }
}
