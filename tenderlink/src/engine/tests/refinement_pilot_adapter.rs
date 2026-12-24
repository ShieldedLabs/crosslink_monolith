//! Boolean projection for the original one-value test matrix. The voting rules
//! live only in the separate executable specification, not in this adapter.
#[path = "../../../../formal/consensus/p108_pilot/spec.rs"]
pub(crate) mod spec;
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct State {
    core: spec::State,
    pub valid: bool,
    pub prevote: Option<bool>,
    pub precommit: Option<bool>,
    pub locked: bool,
    pub certified: bool,
    pub votes: [Option<bool>; 4],
}
impl Default for State {
    fn default() -> Self {
        Self {
            core: spec::State::new(0, None, None),
            valid: false,
            prevote: None,
            precommit: None,
            locked: false,
            certified: false,
            votes: [None; 4],
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub enum Input {
    Proposal(bool),
    Vote(usize, bool),
    Deadline,
}
impl State {
    pub fn step(&mut self, input: Input, weights: [u64; 4], me: usize) {
        self.step_with_policy(input, weights, me, true)
    }
    pub fn step_with_policy(&mut self, input: Input, weights: [u64; 4], me: usize, allowed: bool) {
        let input = match input {
            Input::Proposal(valid) if self.core.proposal.is_none() => spec::Input::Proposal(
                spec::Proposal {
                    header: 1,
                    generation: 0,
                    value: 1,
                    prior: None,
                    justified: false,
                },
                Some(valid),
            ),
            Input::Proposal(valid) => spec::Input::Validity(1, 0, valid),
            Input::Vote(signer, yes) => {
                // The original reference's exploration ignored conflicting
                // second inputs. Preserve that exploration contract here;
                // real differential scenarios never equivocate.
                if self.core.votes[signer].is_some_and(|old| old != yes.then_some(1)) {
                    return;
                }
                spec::Input::Prevote(signer, yes.then_some(1))
            }
            Input::Deadline => spec::Input::PrevoteExpired,
        };
        self.core
            .step(input, weights, Some(me), allowed)
            .expect("scoped input obeys voting premises");
        self.valid = self.core.validity == Some(true);
        self.prevote = self.core.prevote.map(|v| v.is_some());
        self.precommit = self.core.precommit.map(|v| v.is_some());
        self.locked = self.core.lock.is_some();
        self.certified = self.core.valid.is_some();
        self.votes = self.core.votes.map(|v| v.map(|id| id.is_some()));
    }
}
