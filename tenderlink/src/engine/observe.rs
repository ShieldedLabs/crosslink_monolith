//! Read-only observations of frame admission, vote choices and decisions.

use super::*;
use network_trace::{
    choice::{self, number, value},
    retention, rounds,
    tally::{self, Ballot},
};

fn ballot(v: &Vote) -> Ballot {
    content(v.content)
}

fn content(c: VoteContent) -> Ballot {
    let phase = match c.kind {
        VoteKind::Enter => "E",
        VoteKind::Prevote => "V",
        VoteKind::Precommit => "C",
    };
    (c.height.0, c.round, phase, c.signer, c.id)
}

impl<S: Storage> Engine<S> {
    // Read the roles independently of the allocator's search.
    pub(super) fn observe_body_slot(&self, site: BodyAllocation, chosen: Option<usize>) {
        retention::record(|| {
            let d = self.d();
            format!(
                "Body {site:?} {} {} {} {} {} {}",
                number(d.slot.map(|r| r.index)),
                number(d.vc.map(|r| r.proposal.index)),
                number(d.pending.map(|r| r.proposal.index)),
                number(d.proposal_intent.map(|r| r.slot)),
                d.proposal_published,
                number(chosen),
            )
        });
    }

    pub(super) fn observe_certificate_slot(&self, chosen: Option<usize>) {
        retention::record(|| {
            let d = self.d();
            format!(
                "Certificate {} {} {} {}",
                number(d.entry.map(|r| r.index)),
                number(d.vc.map(|r| r.certificate.index)),
                number(d.pending.map(|r| r.certificate.index)),
                number(chosen),
            )
        });
    }

    // Read every physical position independently of the descriptor, including
    // unused pairs and the interval between writing a body and committing it.
    pub(super) fn observe_retention(&self, event: &str, written: Option<usize>) {
        retention::record(|| {
            let d = self.d();
            let reference = |r: Option<(usize, Id)>| {
                r.map_or_else(|| "-".into(), |(i, id)| format!("{i}:{}", value(Some(id))))
            };
            let bodies = [0, 1, 2].map(|i| {
                let h = self.store.header(i);
                let body = self.store.body(i);
                // A zero-byte proposal is possible in the native test engine.
                // Its header, reservation or current write distinguishes it
                // from an empty position in the existing checkpoint format.
                let present = h.is_some()
                    || !body.is_empty()
                    || written == Some(i)
                    || d.reservation() == Some(i);
                format!(
                    "{}:{}:{}:{}:{}:{}",
                    value(h.map(|h| h.identity(self.c()))),
                    value(h.map(|h| h.content.id)),
                    value(present.then(|| self.c().body_id(body))),
                    number(h.map(|h| h.content.height)),
                    number(h.map(|h| h.content.round)),
                    h.is_some_and(|h| h.verify(self.c())),
                )
            });
            let regions = [0, 1, 2, 3].map(|i| {
                let Some(h) = self.store.region_header(i) else {
                    return "-".into();
                };
                // A timeout authorizes the *next* round. A jump names it.
                let (kind, id, round) = match h.kind {
                    CertKind::Polka { id, round } => ("Polka", Some(id), Some(round)),
                    CertKind::Decision { id, round } => ("Decision", Some(id), Some(round)),
                    CertKind::Timeout { round } => ("Entry", None, round.checked_add(1)),
                    CertKind::Jump { round } => ("Entry", None, Some(round)),
                    CertKind::Row { .. } => ("Row", None, None),
                };
                let mut hash = region_hasher(h.kind);
                let mut count = 0;
                for vote in self.store.region_rows(i).iter().flatten() {
                    hash_vote(&mut hash, vote);
                    count += 1;
                }
                format!(
                    "{}:{}:{}:{count}:{kind}:{}:{}:{}",
                    value(Some(h.digest)),
                    value(Some(*hash.finalize().as_bytes())),
                    h.count,
                    value(id),
                    number(round),
                    self.group_valid(Group {
                        kind: h.kind,
                        votes: Votes::Rows(self.store.region_rows(i)),
                    }),
                )
            });
            let slot = |r: SlotRef| (r.index, r.header);
            let region = |r: RegionRef| (r.index, r.digest);
            format!(
                "{event} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
                reference(d.slot.map(slot)),
                reference(d.vc.map(|v| slot(v.proposal))),
                reference(d.pending.map(|p| slot(p.proposal))),
                reference(d.entry.map(region)),
                reference(d.vc.map(|v| region(v.certificate))),
                reference(d.pending.map(|p| region(p.certificate))),
                reference(d.proposal_intent.map(|i| (i.slot, i.content.id))),
                d.proposal_published,
                d.height,
                d.round,
                number(d.valid_round),
                number(written),
                bodies.join(" "),
                regions.join(" "),
            )
        });
    }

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
                d.height.0,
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

    // Snapshot only semantic changes at this height. Capture the actual descriptor
    // after a successful write. Countdown writes and retransmissions need no copy.
    pub(super) fn observe_before(&self, next: &Descriptor) -> Option<Box<Descriptor>> {
        if !choice::enabled() {
            return None;
        }
        let old = self.store.descriptor()?;
        (old.height == next.height
            && (old.step != next.step
                || old.round != next.round
                || old.intents != next.intents
                || old.locked_round != next.locked_round
                || old.locked_id != next.locked_id
                || old.valid_round != next.valid_round
                || old.vc != next.vc
                || old.pending != next.pending
                || old.proposal_intent != next.proposal_intent))
            .then(|| Box::new(old.clone()))
    }

    fn context(&self, d: &Descriptor) -> String {
        format!(
            "{} {} {} {:?}",
            d.height,
            d.round,
            number(self.local_index()),
            d.step
        )
    }

    fn roster(&self) -> String {
        self.c()
            .members
            .iter()
            .map(|m| m.weight.to_string())
            .collect::<Vec<_>>()
            .join(",")
    }

    fn observed_header(h: ProposalContent) -> String {
        format!(
            "{}:{}:{}:{}:{}",
            h.height,
            h.round,
            h.signer,
            number(h.valid_round),
            value(Some(h.id))
        )
    }

    fn observed_proposal(&self, s: SlotRef, d: &Descriptor) -> String {
        let proposal = self.proposal(s);
        format!(
            "{}:{}:{:?}",
            Self::observed_header(proposal.header.content),
            value(Some(self.c().body_id(proposal.body))),
            d.statuses[s.index]
        )
    }

    fn observed_group(group: Group<'_>) -> String {
        let (kind, r, id) = match group.kind {
            CertKind::Polka { round, id } => ("V", round, Some(id)),
            CertKind::Decision { round, id } => ("C", round, Some(id)),
            _ => ("Other", 0, None),
        };
        format!(
            "{kind}:{r}:{}/{}",
            value(id),
            choice::votes(group.votes.iter().map(ballot))
        )
    }

    fn certified(&self, p: Certified, d: &Descriptor) -> String {
        format!(
            "{}/{}",
            self.observed_proposal(p.proposal, d),
            Self::observed_group(self.group(p.certificate))
        )
    }

    pub(super) fn observe_evidence(&self, p: ProposalContent, frame: Frame<'_>) {
        if choice::enabled() && p.valid_round.is_some() {
            for (i, group) in frame.groups.iter().enumerate() {
                if self.group_ok[i] && matches!(group.kind, CertKind::Polka { .. }) {
                    choice::record(|| {
                        format!(
                            "Proof {} {} {} {} {} {}",
                            self.context(self.d()),
                            Self::observed_header(p),
                            Self::observed_group(*group),
                            self.roster(),
                            choice::votes(self.unrefused_group_votes(frame, i).map(ballot)),
                            self.group_holds_quorum_unrefused(frame, i),
                        )
                    });
                }
            }
        }
    }

    pub(super) fn observe_proposed(&self, h: ProposalContent, slot: usize) {
        choice::record(|| {
            format!(
                "Proposed {} {} {}",
                self.context(self.d()),
                Self::observed_header(h),
                value(Some(self.c().body_id(self.store.body(slot))))
            )
        });
        self.observe_order();
    }

    /// The seats that propose the first `n` rounds of this height.
    fn observe_order(&self) {
        choice::record(|| {
            let height = self.d().height;
            let seats = (0..self.c().members.len() as u64).map(|round| self.c().proposer(height, round).to_string());
            format!("Order {} {}", self.context(self.d()), seats.collect::<Vec<_>>().join(","))
        });
    }

    fn roles(&self, d: &Descriptor) -> String {
        let proof = |p: Option<Certified>| p.map_or_else(|| "-".into(), |p| self.certified(p, d));
        let intent =
            |i: usize| d.intents[i].map_or_else(|| "-".into(), |v| choice::vote(content(v)));
        let proposal = d
            .proposal_intent
            .map_or_else(|| "-".into(), |p| Self::observed_header(p.content));
        format!(
            "{}:{} {} {} {} {} {} {}",
            number(d.locked_round),
            value(d.locked_id),
            number(d.valid_round),
            proof(d.vc),
            proof(d.pending),
            intent(1),
            intent(2),
            proposal
        )
    }

    pub(super) fn observe_change(&self, old: &Descriptor) {
        choice::record(|| {
            let d = self.d();
            let slot = old
                .slot
                .map_or_else(|| "-".into(), |s| self.observed_proposal(s, old));
            let checking = old.slot.is_some_and(|s| self.asking[s.index]);
            let timers = old
                .timers
                .map(|t| number(t.active.then_some(t.remaining)))
                .join(",");
            format!(
                "Change {} {} {slot} {} {checking} {timers} {} {} {} {:?} {}",
                self.context(old),
                self.roster(),
                old.justified,
                choice::votes(self.table()),
                self.roles(old),
                d.round,
                d.step,
                self.roles(d)
            )
        });
    }

    pub(super) fn observe_approval(&self, slot: SlotRef, approved: bool) {
        choice::record(|| {
            format!(
                "Host {} {} {approved}",
                self.context(self.d()),
                self.observed_proposal(slot, self.d())
            )
        });
    }

    /// The host's answer about proposing this node's valid value again.
    pub(super) fn observe_offer(&self, valid: SlotRef, approved: bool) {
        choice::record(|| {
            format!(
                "Offer {} {} {approved}",
                self.context(self.d()),
                self.observed_proposal(valid, self.d())
            )
        });
    }

    pub(super) fn observe_signed(&self, vote: &Vote) {
        if vote.content.kind == VoteKind::Prevote {
            rounds::record(|| format!("Prevote {}", self.round_state()));
        }
        choice::record(|| {
            format!(
                "Signed {} {}",
                self.context(self.d()),
                choice::vote(ballot(vote))
            )
        });
    }

    pub(super) fn observe_decision(&self, p: Certified) {
        choice::record(|| {
            format!(
                "Decide {} {} {}",
                self.context(self.d()),
                self.roster(),
                self.certified(p, self.d())
            )
        });
        self.observe_order();
    }

    fn timer_state(&self) -> String {
        self.d()
            .timers
            .map(|t| {
                if t.active {
                    format!("{}:{}:{}", t.height, t.round, t.remaining)
                } else {
                    "-".into()
                }
            })
            .join(",")
    }

    // Keep certificate references to compare roles across a change of round.
    // The raw vote table and own signatures are read separately.
    fn round_state(&self) -> String {
        let d = self.d();
        let t = self.c().timeouts;
        let held = |p: Option<Certified>| {
            p.map_or_else(
                || "-".into(),
                |p| {
                    format!(
                        "{}:{}",
                        value(Some(p.proposal.header)),
                        value(Some(p.certificate.digest))
                    )
                },
            )
        };
        let own = [VoteKind::Enter, VoteKind::Prevote, VoteKind::Precommit]
            .into_iter()
            .filter_map(|k| self.own_current(k))
            .map(ballot);
        format!(
            "{} {} {},{},{},{},{},{} {} {} {} {} {}:{} {}:{} {} {}",
            self.context(d),
            self.roster(),
            t.propose,
            t.prevote,
            t.precommit,
            t.inc_propose,
            t.inc_prevote,
            t.inc_precommit,
            self.timer_state(),
            choice::votes(self.table()),
            u8::from(d.slot.is_some_and(|s| self.asking[s.index])),
            d.slot.is_some(),
            number(d.locked_round),
            value(d.locked_id),
            number(d.valid_round),
            held(d.vc),
            held(d.pending),
            choice::votes(own)
        )
    }

    pub(super) fn observe_height(&self, height: BftHeight64, config: &Config, tau: u64) {
        rounds::record(|| {
            let d = self.d();
            format!(
                "Height {} {height} {} {} {tau} {} {} {} {}",
                self.round_state(),
                value(Some(config.hash)),
                value(Some(d.config)),
                d.height_remaining,
                d.entry.is_some(),
                d.intents.iter().any(Option::is_some),
                d.proposal_intent.is_some()
            )
        });
    }

    pub(super) fn before_entry(&self) -> Option<String> {
        rounds::enabled().then(|| self.round_state())
    }

    pub(super) fn observe_entry(&self, prior: Option<String>) {
        let Some(old) = prior else { return };
        rounds::record(|| {
            let reason = self.d().entry.map_or_else(
                || "-".into(),
                |r| {
                    let group = self.group(r);
                    let (kind, round) = match group.kind {
                        CertKind::Timeout { round } => ("Timeout", round),
                        CertKind::Jump { round } => ("Jump", round),
                        _ => ("Other", 0),
                    };
                    format!(
                        "{kind}:{round}/{}",
                        choice::votes(group.votes.iter().map(ballot))
                    )
                },
            );
            format!("Enter {} {old} {reason}", self.round_state())
        });
    }

    pub(super) fn before_timers(&self) -> Option<String> {
        rounds::enabled().then(|| self.timer_state())
    }

    pub(super) fn observe_timers(&self, event: &str, prior: Option<String>, arg: u64) {
        if let Some(old) = prior {
            rounds::record(|| format!("{event} {} {old} {arg}", self.round_state()));
        }
    }

    pub(super) fn observe_stable(&self) {
        rounds::record(|| format!("Stable {}", self.round_state()));
    }
}

// Keep the signing stream separate from consensus choices. A descriptor change
// may still be buffered, and a signer may return before OWN is written.
fn signing_context(d: &Descriptor) -> String {
    format!(
        "{} {} {} {}:{}",
        choice::value(Some(d.config)),
        d.height,
        d.round,
        choice::number(d.locked_round),
        choice::value(d.locked_id)
    )
}

// Compare exact signed records without emitting signature bytes.
fn signed_record(v: &Vote) -> String {
    format!("{}:{}", choice::vote(ballot(v)), blake3::hash(v.signature.as_bytes()))
}

pub(super) fn write_error() {
    network_trace::signing::record(|| "WriteError".into());
}

pub(super) fn signing_image(event: &str, store: &impl Storage) {
    let Some(d) = store.descriptor() else { return };
    network_trace::signing::record(|| {
        let votes = choice::votes(d.intents[1..].iter().flatten().copied().map(content));
        let own = [VoteKind::Prevote, VoteKind::Precommit]
            .into_iter()
            .filter_map(|k| store.own(k))
            .filter(|v| v.content.height == d.height && v.content.round == d.round)
            .map(signed_record)
            .collect::<Vec<_>>()
            .join(",");
        let own = if own.is_empty() { "-" } else { &own };
        format!("{event} {} {votes} {own}", signing_context(d))
    });
}

pub(super) fn signing_call(d: &Descriptor, v: VoteContent) {
    if v.kind != VoteKind::Enter {
        network_trace::signing::record(|| {
            format!("Call {} {}", signing_context(d), choice::vote(content(v)))
        });
    }
}

pub(super) fn signed_vote(event: &str, v: &Vote) {
    if v.content.kind != VoteKind::Enter {
        network_trace::signing::record(|| format!("{event} {}", signed_record(v)));
    }
}
