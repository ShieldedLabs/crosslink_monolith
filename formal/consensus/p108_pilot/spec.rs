//! Executable voting specification for one height, four weighted seats and
//! distinct authenticated prevotes. Values are abstract IDs; None is nil.
//! Proposal authentication, certificate authenticity and round-entry evidence
//! are premises supplied by the caller, not checked by this rule interpreter.
//! Runtime clocks, decisions and persistence are separate refinements.
pub type Value = u8;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
    Propose,
    Prevote,
    Precommit,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Certified {
    pub round: u64,
    pub value: Value,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Proposal {
    /// Equality token for the complete signed header, including its signature.
    pub header: u8,
    /// The durable acquisition generation for this slot and signed header.
    pub generation: u64,
    pub value: Value,
    pub prior: Option<u64>,
    pub justified: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Proposal(Proposal, Option<bool>),
    /// A completed answer for this exact signed header and acquisition.
    Validity(u8, u64, bool),
    Prevote(usize, Option<Value>),
    ProposeExpired,
    PrevoteExpired,
    Poll,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Approval(Value),
    Prevote(Option<Value>),
    ReplayPrevote(Option<Value>),
    Valid(Certified),
    Lock(Certified),
    Precommit(Option<Value>),
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct State {
    pub round: u64,
    pub phase: Phase,
    pub lock: Option<Certified>,
    pub valid: Option<Certified>,
    pub proposal: Option<Proposal>,
    pub validity: Option<bool>,
    pub prevote: Option<Option<Value>>,
    pub precommit: Option<Option<Value>>,
    pub votes: [Option<Option<Value>>; 4],
    pub prevote_timer_armed: bool,
}
enum Replies<'a> {
    Constant(bool),
    Recorded { values: &'a [bool], used: usize },
}
impl Replies<'_> {
    fn ask(&mut self, value: Value, out: &mut Vec<Effect>) -> Result<bool, &'static str> {
        out.push(Effect::Approval(value));
        match self {
            Self::Constant(value) => Ok(*value),
            Self::Recorded { values, used } => {
                let value = *values.get(*used).ok_or("incomplete approval replies")?;
                *used += 1;
                Ok(value)
            }
        }
    }
}
impl State {
    pub fn new(round: u64, lock: Option<Certified>, valid: Option<Certified>) -> Self {
        assert!(lock.is_none_or(|v| v.round < round));
        assert!(valid.is_none_or(|v| v.round < round));
        Self {
            round,
            phase: Phase::Propose,
            lock,
            valid,
            proposal: None,
            validity: None,
            prevote: None,
            precommit: None,
            votes: [None; 4],
            prevote_timer_armed: false,
        }
    }
    /// Round-entry evidence is an external premise for this scoped model.
    pub fn enter_round(&mut self, round: u64) {
        assert!(round > self.round);
        *self = Self::new(round, self.lock, self.valid);
    }
    pub fn step(
        &mut self,
        input: Input,
        weights: [u64; 4],
        me: Option<usize>,
        allowed: bool,
    ) -> Result<Vec<Effect>, &'static str> {
        let mut next = self.clone();
        let effects = next.react(input, weights, me, &mut Replies::Constant(allowed))?;
        *self = next;
        Ok(effects)
    }
    /// Every external approval reply is an ordered input. Missing or surplus
    /// replies make the evidence incomplete; no successor is accepted.
    pub fn step_recorded(
        &mut self,
        input: Input,
        weights: [u64; 4],
        me: Option<usize>,
        replies: &[bool],
    ) -> Result<Vec<Effect>, &'static str> {
        self.steps_recorded(&[input], weights, me, replies)
    }
    /// An adapter may map one concrete API call to several protocol reactions.
    /// Preserve their effects and replies in order; never discard a reaction.
    pub fn steps_recorded(
        &mut self,
        inputs: &[Input],
        weights: [u64; 4],
        me: Option<usize>,
        replies: &[bool],
    ) -> Result<Vec<Effect>, &'static str> {
        let mut next = self.clone();
        let mut supplied = Replies::Recorded {
            values: replies,
            used: 0,
        };
        let mut effects = Vec::new();
        for input in inputs {
            effects.extend(next.react(*input, weights, me, &mut supplied)?);
        }
        if let Replies::Recorded { values, used } = supplied {
            if used != values.len() {
                return Err("surplus approval replies");
            }
        }
        *self = next;
        Ok(effects)
    }
    fn react(
        &mut self,
        input: Input,
        weights: [u64; 4],
        me: Option<usize>,
        replies: &mut Replies<'_>,
    ) -> Result<Vec<Effect>, &'static str> {
        assert!(weights.iter().all(|w| *w > 0));
        assert!(me.is_none_or(|m| m < 4));
        let mut out = Vec::new();
        match input {
            Input::Proposal(p, status) => {
                if p.prior.is_some_and(|r| r >= self.round) {
                    return Err("proposal prior is not earlier");
                }
                if self.proposal.is_some_and(|old| {
                    old.header == p.header && (old.value != p.value || old.prior != p.prior)
                }) {
                    return Err("same signed header changed its content");
                }
                let exact = self.proposal.is_some_and(|old| {
                    old.header == p.header && old.generation == p.generation
                });
                let justified =
                    p.justified || (exact && self.proposal.is_some_and(|old| old.justified));
                self.proposal = Some(Proposal { justified, ..p });
                self.validity = if exact {
                    match (self.validity, status) {
                        (Some(true), _) | (_, Some(true)) => Some(true),
                        (_, Some(false)) => Some(false),
                        (old, None) => old,
                    }
                } else {
                    status
                };
            }
            Input::Validity(header, generation, yes) => {
                let proposal = self.proposal.ok_or("validity without proposal")?;
                if proposal.header != header || proposal.generation != generation {
                    return Err("validity for stale acquisition");
                }
                if self.validity == Some(true) && !yes {
                    return Err("validity downgrade");
                }
                self.validity = Some(yes);
            }
            Input::Prevote(signer, value) => {
                if signer >= 4 {
                    return Err("signer outside roster");
                }
                // The scoped input contract permits one choice per signer.
                if self.votes[signer].is_some_and(|old| old != value) {
                    return Err("equivocating input outside scope");
                }
                self.votes[signer] = Some(value);
            }
            Input::ProposeExpired | Input::PrevoteExpired | Input::Poll => {}
        }
        if self.phase == Phase::Propose {
            let choice = if input == Input::ProposeExpired {
                Some(None)
            } else {
                if let Some(p) = self.proposal {
                    match self.validity {
                        None => None,
                        Some(false) => Some(None),
                        Some(true) if p.prior.is_some() && !p.justified => None,
                        Some(true) => {
                            let excluded = self.lock.is_some_and(|l| {
                                l.value != p.value && p.prior.is_none_or(|r| l.round > r)
                            });
                            if excluded {
                                Some(None)
                            } else if me.is_none() || replies.ask(p.value, &mut out)? {
                                Some(Some(p.value))
                            } else {
                                None
                            }
                        }
                    }
                } else {
                    None
                }
            };
            if let Some(choice) = choice {
                self.phase = Phase::Prevote;
                if let Some(me) = me {
                    self.prevote = Some(choice);
                    self.votes[me] = Some(choice);
                    out.push(Effect::Prevote(choice));
                }
            }
        }
        let total: u128 = weights.iter().map(|&w| u128::from(w)).sum();
        let quorum = |value: Option<Value>| {
            let weight: u128 = weights
                .iter()
                .zip(self.votes)
                .filter(|(_, v)| *v == Some(value))
                .map(|(&w, _)| u128::from(w))
                .sum();
            3 * weight > 2 * total
        };
        if let Some(p) = self.proposal {
            if matches!(self.phase, Phase::Prevote | Phase::Precommit)
                && self.validity == Some(true)
                && quorum(Some(p.value))
                && self.valid.is_none_or(|v| v.round < self.round)
                && (me.is_none() || replies.ask(p.value, &mut out)?)
            {
                let certified = Certified {
                    round: self.round,
                    value: p.value,
                };
                self.valid = Some(certified);
                out.push(Effect::Valid(certified));
                if self.phase == Phase::Prevote {
                    self.lock = Some(certified);
                    out.push(Effect::Lock(certified));
                    self.phase = Phase::Precommit;
                    if me.is_some() {
                        self.precommit = Some(Some(p.value));
                        out.push(Effect::Precommit(Some(p.value)));
                    }
                }
            }
        }
        if self.phase == Phase::Prevote {
            let any: u128 = weights
                .iter()
                .zip(self.votes)
                .filter(|(_, v)| v.is_some())
                .map(|(&w, _)| u128::from(w))
                .sum();
            if 3 * any > 2 * total && !self.prevote_timer_armed {
                self.prevote_timer_armed = true;
                if let Some(choice) = self.prevote {
                    out.push(Effect::ReplayPrevote(choice));
                }
            }
        }
        if self.phase == Phase::Prevote && (input == Input::PrevoteExpired || quorum(None)) {
            self.phase = Phase::Precommit;
            if me.is_some() {
                self.precommit = Some(None);
                out.push(Effect::Precommit(None));
            }
        }
        Ok(out)
    }
}
