//! Read-only adapter at the boundary between frame admission and drive.

use super::*;
use network_trace::tally::{self, Ballot};

fn ballot(v: &Vote) -> Ballot {
    let c = v.content;
    let phase = match c.kind {
        VoteKind::Enter => "E",
        VoteKind::Prevote => "V",
        VoteKind::Precommit => "C",
    };
    (c.height, c.round, phase, c.signer, c.id)
}

impl<S: Storage> Engine<S> {
    fn table(&self) -> impl Iterator<Item = Ballot> + '_ {
        self.pv.iter().chain(&self.pc).flatten().map(ballot)
    }

    pub(super) fn observe_tally(&self, f: Frame<'_>) -> Option<tally::Frame> {
        tally::enabled().then(|| {
            let d = self.d();
            let own = [VoteKind::Prevote, VoteKind::Precommit]
                .into_iter()
                .filter_map(|k| self.own_current(k));
            let accepted = (0..self.rx_positions.len()).filter_map(|i| self.accepted_vote(f, i));
            tally::Frame::new(
                d.height,
                d.round,
                d.step != Step::PreRound,
                self.local_index(),
                self.c().members.iter().map(|m| m.weight),
            )
            .inputs(
                own.map(ballot),
                self.table(),
                accepted.map(ballot),
                self.rx_positions.len(),
            )
        })
    }

    pub(super) fn finish_tally(&self, t: tally::Frame) {
        let d = self.d();
        let entry = d
            .entry
            .filter(|_| d.round != t.round)
            .map(|r| self.group(r));
        let target = entry.and_then(|g| match g.kind {
            CertKind::Jump { round } => Some(round),
            _ => None,
        });
        let proof = entry.into_iter().flat_map(|g| g.votes.iter()).map(ballot);
        let counts = [VoteKind::Prevote, VoteKind::Precommit].map(|k| {
            let w = self.row_weight(k, None);
            (w, self.c().quorum(w))
        });
        t.finish(d.round, target, proof, self.table(), counts);
    }
}
