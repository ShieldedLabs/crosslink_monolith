//! Compare the recovered voting boundary with the existing P-108 voting rules.
use super::*;
#[path = "../../../../formal/consensus/p108_pilot/spec.rs"]
mod spec;

pub(super) struct Refinement {
    state: spec::State,
    remaining: u64,
    weights: [u64; 4],
    seat: usize,
    sends: usize,
}

impl Refinement {
    pub(super) fn recover(e: &Engine<impl Storage>, out: &Out) -> Self {
        let d = e.d();
        let timer = d.timers[2];
        assert!(timer.active && timer.remaining > 1);
        assert_eq!((timer.height, timer.round), (d.height, d.round));
        let weights = std::array::from_fn(|seat| e.c().members()[seat].weight);
        let seat = e.local_index().expect("the recovered engine is a voter");
        let mut state = spec::State::new(d.round, None, None);
        assert_eq!(
            state
                .step_recorded(spec::Input::ProposeExpired, weights, Some(seat), &[])
                .unwrap(),
            [spec::Effect::Prevote(None)]
        );
        // The checkpoint retains the local nil prevote and countdown. The peer
        // rows that originally armed the timer were volatile.
        state.prevote_timer_armed = true;
        assert!(e.pv.iter().enumerate().all(|(i, vote)| {
            vote.as_ref().map(|v| v.content.id) == (i == seat).then_some(None)
        }));
        assert!(agrees(&state, &[], e, &[], seat));
        Self {
            state,
            remaining: timer.remaining,
            weights,
            seat,
            sends: out.sent.len(),
        }
    }

    pub(super) fn elapse(&mut self, e: &Engine<impl Storage>, out: &Out, elapsed: u64) {
        assert!(elapsed > 0 && elapsed <= self.remaining);
        self.remaining -= elapsed;
        assert_eq!(e.d().timers[2].remaining, self.remaining);
        let expired = self.remaining == 0;
        let input = if expired {
            spec::Input::PrevoteExpired
        } else {
            spec::Input::Poll
        };
        let before = self.state.clone();
        let effects = self
            .state
            .step_recorded(input, self.weights, Some(self.seat), &[])
            .unwrap();
        let actual = &out.sent[self.sends..];
        assert!(agrees(&self.state, &effects, e, actual, self.seat));
        if expired {
            assert!(!agrees(&self.state, &effects, e, &[], self.seat));
        } else {
            let mut premature = before;
            let effects = premature
                .step_recorded(
                    spec::Input::PrevoteExpired,
                    self.weights,
                    Some(self.seat),
                    &[],
                )
                .unwrap();
            assert!(!agrees(&premature, &effects, e, actual, self.seat));
        }
        self.sends = out.sent.len();
        assert!(out.decisions.is_empty() && out.acquire == 0 && out.retries == 0);
    }
}

fn agrees(
    state: &spec::State,
    effects: &[spec::Effect],
    e: &Engine<impl Storage>,
    actual: &[(Target, Option<Vote>, Option<Header>, Message)],
    seat: usize,
) -> bool {
    let step = match state.phase {
        spec::Phase::Propose => Step::Propose,
        spec::Phase::Prevote => Step::Prevote,
        spec::Phase::Precommit => Step::Precommit,
    };
    let d = e.d();
    let own = e.own_current(VoteKind::Precommit);
    let expected = state.precommit.map(|choice| {
        assert_eq!(choice, None, "the recovered fixture has only nil votes");
        VoteContent {
            height: d.height,
            round: state.round,
            kind: VoteKind::Precommit,
            id: None,
            signer: seat as u32,
        }
    });
    d.step == step
        && d.round == state.round
        && d.slot.is_none()
        && d.pending.is_none()
        && d.locked_id.is_none()
        && d.locked_round.is_none()
        && d.valid_round.is_none()
        && d.intents[VoteKind::Precommit.index()] == expected
        && own.map(|v| v.content) == expected
        && match (effects, actual) {
            ([], []) => true,
            (
                [spec::Effect::Precommit(None)],
                [(Target::All, Some(v), None, Message::Ordinary)],
            ) => Some(v) == own && v.verify(e.c()),
            _ => false,
        }
}
