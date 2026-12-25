use super::*;

impl<S: Storage> Engine<S> {
    pub(super) fn group_valid(&self, g: Group<'_>) -> bool {
        self.group_valid_with_outer(g, None)
    }
    /// Whether this node leaves a received vote uncounted for lacking its signer's newest hot
    /// key's co-signature (`KeyWatch::refuses`). Only what arrives is refused: a group this node
    /// already holds (recovery, its own regions) was admitted when it arrived and stays valid.
    fn refused(&self, v: &Vote) -> bool {
        self.c().members.get(v.content.signer as usize).is_some_and(|m| self.key.watch().refuses(m, v.content.height, v.cosig.as_ref()))
    }
    /// As [`Engine::refused`], for a received proposal header (`KeyWatch::refuses_proposal`).
    fn refused_header(&self, h: &Header) -> bool {
        self.c().members.get(h.content.signer as usize).is_some_and(|m| self.key.watch().refuses_proposal(m, h.content.height, h.cosig.as_ref()))
    }
    /// Whether group `group` of `f`, valid by the chain's rule, still holds its quorum without
    /// the votes this node refused on arrival (`rx_refused`): only then does it stand here as the
    /// certificate it claims to be. Called after `index_frame`.
    pub(super) fn group_holds_quorum_unrefused(&self, f: Frame<'_>, group: usize) -> bool {
        let weight = self
            .unrefused_group_votes(f, group)
            .map(|v| self.c().members[v.content.signer as usize].weight)
            .sum();
        self.group_ok[group] && self.c().quorum(weight)
    }
    pub(super) fn unrefused_group_votes<'a>(
        &'a self,
        f: Frame<'a>,
        group: usize,
    ) -> impl Iterator<Item = &'a Vote> + 'a {
        let first = usize::from(f.outer.is_some());
        (first..self.rx_positions.len())
            .filter(move |&position| self.rx_positions[position].0 == group)
            .filter_map(move |position| self.accepted_vote(f, position))
    }
    // Only a fully verified, current-frame outer vote may supply this shortcut.
    // Equality includes the signature bytes; group kind, distinctness and weight
    // are still checked independently. Recovery has no verified outer to reuse.
    fn group_valid_with_outer(&self, g: Group<'_>, verified_outer: Option<&Vote>) -> bool {
        let n = self.c().members.len();
        if g.votes.is_empty() || g.votes.len() > n {
            return false;
        }
        let mut weight = 0;
        for (i, v) in g.votes.iter().enumerate() {
            let c = v.content;
            if c.height != self.d().height
                || !(verified_outer == Some(v) || v.verify_noting(self.c(), self.key.watch()))
                || g.votes.iter().take(i).any(|x| x.content.signer == c.signer)
            {
                return false;
            }
            let matches = match g.kind {
                CertKind::Polka { round, id } => {
                    c.kind == VoteKind::Prevote && c.round == round && c.id == Some(id)
                }
                CertKind::Decision { round, id } => {
                    c.kind == VoteKind::Precommit && c.round == round && c.id == Some(id)
                }
                CertKind::Timeout { round } => c.kind == VoteKind::Precommit && c.round == round,
                CertKind::Jump { round } => c.round >= round,
                CertKind::Row { round, kind } => {
                    kind != VoteKind::Enter && c.round == round && c.kind == kind
                }
            };
            if !matches {
                return false;
            }
            weight += self.c().members[c.signer as usize].weight;
        }
        match g.kind {
            CertKind::Polka { .. } | CertKind::Decision { .. } | CertKind::Timeout { .. } => {
                self.c().quorum(weight)
            }
            CertKind::Jump { .. } => self.c().witness(weight),
            CertKind::Row { .. } => true,
        }
    }
    pub(super) fn accepted_vote<'a>(&self, f: Frame<'a>, position: usize) -> Option<&'a Vote> {
        let &(group, row) = self.rx_positions.get(position)?;
        if position == 0 && f.outer.is_some() {
            return f.outer.filter(|_| self.outer_ok);
        }
        if !self.group_ok[group] || self.rx_refused[position] {
            return None;
        }
        match f.groups[group].votes {
            Votes::Dense(votes) => votes.get(row),
            Votes::Rows(votes) => votes.get(row).and_then(Option::as_ref),
        }
    }
    fn positions(f: Frame<'_>) -> usize {
        usize::from(f.outer.is_some()) + f.groups.iter().map(|g| g.votes.len()).sum::<usize>()
    }
    pub(super) fn clear_rx(&mut self) {
        self.rx_positions.clear();
        self.rx_refused.clear();
        self.rx_weights.clear();
        self.outer_ok = false;
        self.group_ok.fill(false);
        self.selected.fill(None);
    }
    // Called only after admission. Each signature is checked at most once;
    // physical coordinates make later accepted-vote reads O(1), even for Rows.
    pub(super) fn index_frame(&mut self, f: Frame<'_>) {
        self.clear_rx();
        self.outer_ok = f.outer.is_some_and(|v| {
            v.content.height == self.d().height && v.verify_noting(self.c(), self.key.watch()) && !self.refused(v)
        });
        if f.outer.is_some() {
            self.rx_positions.push((0, 0));
            self.rx_refused.push(false);
        }
        for (group, g) in f.groups.iter().enumerate() {
            let outer = f.outer.filter(|_| self.outer_ok);
            self.group_ok[group] = self.group_valid_with_outer(*g, outer);
            // Optimistic refusal, on arrival, vote by vote: a refused vote is left out as if it
            // had not arrived, and the group's other votes still count, so a stale vote attached
            // to honest ones cannot get them refused. Whether the group still stands as a
            // certificate is `group_holds_quorum_unrefused`. A decision certificate is final by
            // the chain's rule, which counts old-key votes until the roster names the new key:
            // refusing one would only keep this node from a height every other node has decided,
            // never undo it.
            let refusing = self.group_ok[group] && !matches!(g.kind, CertKind::Decision { .. });
            // Sparse Rows keep their physical row index.
            let (dense, rows) = match g.votes {
                Votes::Dense(votes) => (votes, &[][..]),
                Votes::Rows(votes) => (&[][..], votes),
            };
            let present = dense.iter().map(Some).chain(rows.iter().map(Option::as_ref));
            for (row, v) in present.enumerate() {
                let Some(v) = v else { continue };
                let refused = refusing && outer != Some(v) && self.refused(v);
                self.rx_positions.push((group, row));
                self.rx_refused.push(refused);
            }
        }
        self.rx_weights.resize(self.rx_positions.len(), 0);
    }
    // P <= N+1 admitted positions. Lazily cache a conflicting vote's tuple
    // weight in O(N+P) work; all repairs together take O(P*(N+P)) worst case.
    // Common nonconflicting frames need no weight scan. Distinctness is per
    // (round, kind, id), NOT per frame: equivocations may contribute a signer
    // to several different tuple weights. Zero means uncached (weights >= 1).
    pub(super) fn rx_weight(&mut self, f: Frame<'_>, position: usize) -> u64 {
        if self.rx_weights[position] != 0 {
            return self.rx_weights[position];
        }
        let c = self
            .accepted_vote(f, position)
            .expect("accepted RX vote")
            .content;
        let mut weight = 0;
        self.selected.fill(None);
        for i in 0..self.rx_positions.len() {
            if let Some(v) = self.accepted_vote(f, i) {
                let x = v.content;
                if (x.round, x.kind, x.id) == (c.round, c.kind, c.id) {
                    let signer = x.signer as usize;
                    if self.selected[signer].is_none() {
                        self.selected[signer] = Some(i);
                        weight += self.c().members[signer].weight;
                    }
                }
            }
        }
        for i in 0..self.rx_positions.len() {
            if self.accepted_vote(f, i).is_some_and(|v| {
                let x = v.content;
                (x.round, x.kind, x.id) == (c.round, c.kind, c.id)
            }) {
                self.rx_weights[i] = weight;
            }
        }
        weight
    }
    // Reuse the jump/weight scratch only after jump staging has finished. Keep
    // the FIRST matching RX precommit, and always prefer the retained PC row.
    pub(super) fn index_timeout(&mut self, f: Frame<'_>) {
        self.selected.fill(None);
        for position in 0..self.rx_positions.len() {
            if let Some(v) = self.accepted_vote(f, position) {
                let c = v.content;
                if c.round == self.d().round && c.kind == VoteKind::Precommit {
                    let selected = &mut self.selected[c.signer as usize];
                    if selected.is_none() {
                        *selected = Some(position);
                    }
                }
            }
        }
    }
    pub(super) fn timeout_vote(&self, f: Frame<'_>, signer: usize) -> Option<Vote> {
        self.pc[signer]
            .clone()
            .or_else(|| self.selected[signer].and_then(|i| self.accepted_vote(f, i).cloned()))
    }
    fn timeout_weight(&self, f: Frame<'_>) -> u64 {
        (0..self.c().members.len())
            .filter(|i| self.timeout_vote(f, *i).is_some())
            .map(|i| self.c().members[i].weight)
            .sum()
    }
    /// `status` is a validity answer the caller already holds for the frame's
    /// body, or `None` when the host has not been asked yet.
    pub fn receive(
        &mut self,
        frame: Frame<'_>,
        status: Option<Status>,
        sink: &mut impl Sink,
    ) -> Result<()> {
        self.receive_body(frame, status, None, sink)
    }
    /// Runtime-only ingress for immutable bytes whose configured hash was
    /// checked at assembly. The token is not header/certificate or validity
    /// authority: all other receive checks run, with no validity answer yet (`None`).
    pub(super) fn receive_checked_body(
        &mut self,
        frame: Frame<'_>,
        body: &checked_body::CheckedBody,
        sink: &mut impl Sink,
    ) -> Result<()> {
        // Never trust the frame's separate body slice, even if the token matches
        // its header. Only the exact immutable allocation checked by the token
        // may take this path; no token is persisted or reused across recovery.
        let frame = Frame {
            proposal: frame.proposal.map(|p| Proposal {
                header: p.header,
                body: body.bytes(),
            }),
            ..frame
        };
        self.receive_body(frame, None, Some(body), sink)
    }
    fn receive_body(
        &mut self,
        frame: Frame<'_>,
        status: Option<Status>,
        checked: Option<&checked_body::CheckedBody>,
        sink: &mut impl Sink,
    ) -> Result<()> {
        let r = self
            .receive_inner(frame, status, checked, sink)
            .and_then(|()| {
                // A completed retained body must survive even when its validity is
                // pending and Guided mode emits no proposal or signer output.
                if frame.proposal.is_some() {
                    self.publication_checkpoint()?;
                }
                Ok(())
            });
        self.clear_rx();
        self.finish(r)
    }
    fn receive_inner(
        &mut self,
        f: Frame<'_>,
        status: Option<Status>,
        checked: Option<&checked_body::CheckedBody>,
        sink: &mut impl Sink,
    ) -> Result<()> {
        self.check()?;
        let n = self.c().members.len();
        if f.groups.len() > n + 1
            || f.groups.iter().any(|g| g.votes.storage_len() > n)
            || Self::positions(f) > n + 1
            || f.proposal.is_some_and(|p| p.body.len() > self.c().max_body)
        {
            return Err(Error::Invalid);
        }
        let verified = if let Some(p) = f.proposal {
            if p.header.content.height != self.d().height || !p.header.verify(self.c()) {
                return Err(Error::Invalid);
            }
            if let Some(body) = checked {
                if !body.matches(self.c(), self.d().height, p.header.content.id) {
                    return Err(Error::Invalid);
                }
            } else {
                #[cfg(test)]
                checked_body::record_hash(p.body.len());
                if self.c().body_id(p.body) != p.header.content.id {
                    return Err(Error::Invalid);
                }
            }
            Some(VerifiedProposal {
                config: self.c().hash,
                proposal: p,
            })
        } else {
            if checked.is_some() {
                return Err(Error::Invalid);
            }
            None
        };
        // Optimistic refusal of a proposal: an old-key header without the newest key's
        // co-signature is left out of the frame, as if it had not arrived, so it is not installed,
        // relayed or voted on; the frame's votes are still taken. A decision message's proposal
        // is the decided block, which refusing could not undo, so it is never refused.
        let (f, verified) = match f.proposal {
            Some(p) if f.message != Message::Dec && self.refused_header(p.header) => {
                (Frame { proposal: None, ..f }, None)
            }
            _ => (f, verified),
        };
        self.index_frame(f);
        if f.message == Message::Dec {
            if let Some(verified) = verified {
                let p = verified.proposal;
                for (index, g) in f.groups.iter().enumerate() {
                    if g.kind
                        == (CertKind::Decision {
                            round: p.header.content.round,
                            id: p.header.content.id,
                        })
                        && self.group_ok[index]
                    {
                        if self.d().step != Step::Decided {
                            self.pin(verified, *g, status)?;
                            self.drive(sink)?;
                        }
                        return Ok(());
                    }
                }
            }
            return Err(Error::Invalid);
        }
        if self.d().step == Step::Decided {
            return Ok(());
        }
        // A verified fresh copy can resolve retained evidence even when its
        // round/header is not eligible to replace the current proposal slot.
        if let Some(p) = f.proposal {
            self.resolve_header(p.header.identity(self.c()), status)?;
        }
        let tally = self.observe_tally(f);
        if self.d().step != Step::PreRound {
            self.jump(f, sink)?;
        }
        // Independent complete groups repair rows, but never own signing bytes.
        for position in 0..self.rx_positions.len() {
            let Some(v) = self.accepted_vote(f, position).cloned() else {
                continue;
            };
            if v.content.round != self.d().round || v.content.kind == VoteKind::Enter {
                continue;
            }
            let signer = v.content.signer as usize;
            if signer == self.me && self.own_current(v.content.kind).is_some() {
                continue;
            }
            let old = if v.content.kind == VoteKind::Prevote {
                self.pv[signer].clone()
            } else {
                self.pc[signer].clone()
            };
            if old.as_ref().is_none_or(|old| old.content == v.content) || {
                let weight = self.rx_weight(f, position);
                self.c().quorum(weight)
            } {
                // The same vote again without the co-signature already held keeps that one.
                let v = match old {
                    Some(old) if old == v && v.cosig.is_none() => old,
                    _ => v,
                };
                if v.content.kind == VoteKind::Prevote {
                    self.pv[signer] = Some(v);
                } else {
                    self.pc[signer] = Some(v);
                }
            }
        }
        if let Some(tally) = tally {
            self.finish_tally(tally);
        }
        if let Some(verified) = verified {
            let p = verified.proposal;
            if p.header.content.round == self.d().round {
                let id = p.header.content.id;
                let replace = self.d().slot.is_none_or(|old| {
                    let old_id = self.proposal(old).header.content.id;
                    old.header == p.header.identity(self.c())
                        || ((self
                            .c()
                            .quorum(self.row_weight(VoteKind::Prevote, Some(Some(id))))
                            || self
                                .c()
                                .quorum(self.row_weight(VoteKind::Precommit, Some(Some(id)))))
                            && !(self
                                .c()
                                .quorum(self.row_weight(VoteKind::Prevote, Some(Some(old_id))))
                                || self.c().quorum(
                                    self.row_weight(VoteKind::Precommit, Some(Some(old_id))),
                                )))
                });
                if replace {
                    self.observe_evidence(p.header.content, f);
                    let exact = self
                        .d()
                        .slot
                        .is_some_and(|s| s.header == p.header.identity(self.c()));
                    if !exact {
                        let mut d = self.d().clone();
                        d.slot = None;
                        d.justified = false;
                        self.commit(d)?;
                        let s = self.install(verified, status, BodyAllocation::Current)?;
                        let mut d = self.d().clone();
                        d.slot = Some(s);
                        d.justified = false;
                        self.commit(d)?;
                    } else {
                        // A "no" supplied with an exact copy answers a check
                        // still in flight; the stored status is Invalid already.
                        if status == Some(Status::Invalid) {
                            if let Some(slot) = self.d().slot {
                                self.asking[slot.index] = false;
                            }
                        }
                        self.resolve_header(p.header.identity(self.c()), status)?;
                    }
                    if p.header.content.valid_round.is_some_and(|vr| {
                        f.groups.iter().enumerate().any(|(i, g)| {
                            g.kind == (CertKind::Polka { round: vr, id })
                                && self.group_holds_quorum_unrefused(f, i)
                        })
                    }) {
                        let mut d = self.d().clone();
                        d.justified = true;
                        self.commit(d)?;
                    }
                }
            }
        }
        self.drive(sink)?;
        if self.d().step != Step::PreRound
            && self.d().step != Step::Decided
            && self.d().timers[3].active
            && self.d().timers[3].remaining == 0
        {
            // drive may have entered a new round; select timeout evidence for
            // the round as it stands now, only when its timer needs evidence.
            self.index_timeout(f);
            if self.c().quorum(self.timeout_weight(f)) {
                let r = self.d().round;
                let entry =
                    self.stage_selected(CertKind::Timeout { round: r }, Selection::Timeout(f))?;
                self.start(
                    r.checked_add(1).ok_or(Error::Exhausted)?,
                    Some(entry),
                    false,
                    sink,
                )?;
            }
        }
        if !matches!(self.d().step, Step::PreRound | Step::Decided) {
            if let Some(v) = f.outer {
                if self.emission != Emission::Guided
                    && v.content.kind == VoteKind::Enter
                    && self.current(v)
                    && self.outer_ok
                    && v.content.signer as usize != self.me
                    && !self.replied[v.content.signer as usize]
                    && self.d().slot.is_some()
                    && self.c().proposer(self.d().height, self.d().round) == self.me
                {
                    self.emit_proposal(Target::Peer(v.content.signer), sink)?;
                    self.replied[v.content.signer as usize] = true;
                }
            }
        }
        self.drive(sink)
    }
    fn jump(&mut self, f: Frame<'_>, sink: &mut impl Sink) -> Result<()> {
        self.selected.fill(None);
        let current = self.d().round;
        for position in 0..self.rx_positions.len() {
            let Some(v) = self.accepted_vote(f, position) else {
                continue;
            };
            let c = v.content;
            let signer = c.signer as usize;
            if signer == self.me || c.round <= current {
                continue;
            }
            let better = self.selected[signer].is_none_or(|old| {
                let old = self.accepted_vote(f, old).unwrap().content;
                (c.round, c.kind) > (old.round, old.kind)
                    || ((c.round, c.kind) == (old.round, old.kind) && c.id < old.id)
            });
            if better {
                self.selected[signer] = Some(position);
            }
        }
        let mut target = None;
        for position in self.selected.iter().flatten() {
            let round = self.accepted_vote(f, *position).unwrap().content.round;
            let weight = self
                .selected
                .iter()
                .enumerate()
                .filter(|(_, p)| {
                    p.is_some_and(|p| self.accepted_vote(f, p).unwrap().content.round >= round)
                })
                .map(|(s, _)| self.c().members[s].weight)
                .sum();
            if self.c().witness(weight) && target.is_none_or(|r| round > r) {
                target = Some(round);
            }
        }
        if let Some(round) = target {
            for signer in 0..self.selected.len() {
                if self.selected[signer]
                    .is_some_and(|i| self.accepted_vote(f, i).unwrap().content.round < round)
                {
                    self.selected[signer] = None;
                }
            }
            let entry = self.stage_selected(CertKind::Jump { round }, Selection::Frame(f))?;
            self.start(round, Some(entry), false, sink)?;
        }
        Ok(())
    }
    /// `status: None` means no answer came with the body: it is stored as
    /// Invalid ("no") and marked `asking` until the host check started for it
    /// answers or the body is retired.
    fn install(
        &mut self,
        verified: VerifiedProposal<'_>,
        status: Option<Status>,
        site: BodyAllocation,
    ) -> Result<SlotRef> {
        let p = verified.proposal;
        let identity = p.header.identity(self.c());
        for i in 0..3 {
            if self.slot_referenced(i) && self.store.header(i) == Some(p.header) {
                self.resolve_header(identity, status)?;
                return Ok(SlotRef {
                    index: i,
                    header: identity,
                });
            }
        }
        let index = self.slot_free(site)?;
        self.store.write_received(index, verified)?;
        self.observe_retention("Install", Some(index));
        let mut d = self.d().clone();
        d.statuses[index] = status.unwrap_or(Status::Invalid);
        self.asking[index] = status.is_none();
        d.body_generations[index] = d.next_generation;
        d.next_generation = d.next_generation.checked_add(1).ok_or(Error::Exhausted)?;
        self.commit(d)?;
        Ok(SlotRef {
            index,
            header: identity,
        })
    }
    fn pin(
        &mut self,
        verified: VerifiedProposal<'_>,
        g: Group<'_>,
        status: Option<Status>,
    ) -> Result<()> {
        if self.d().pending.is_some() {
            self.resolve_header(verified.proposal.header.identity(self.c()), status)?;
            return Ok(());
        }
        let slot = self.install(verified, status, BodyAllocation::Decision)?;
        let region = self.stage_selected(g.kind, Selection::Group(g))?;
        let mut d = self.d().clone();
        d.pending = Some(Certified {
            proposal: slot,
            certificate: region,
        });
        self.commit(d)
    }
    /// A host answer is bound to the exact signed header. Equal body IDs alone
    /// do not authorize another proposal slot or acquisition generation.
    fn resolve_header(&mut self, header: Id, status: Option<Status>) -> Result<()> {
        if status != Some(Status::Valid) {
            return Ok(());
        }
        let mut d = self.d().clone();
        let mut changed = false;
        for s in [
            d.slot,
            d.vc.map(|v| v.proposal),
            d.pending.map(|p| p.proposal),
        ]
        .into_iter()
        .flatten()
        {
            if s.header == header && d.statuses[s.index] != Status::Valid {
                d.statuses[s.index] = Status::Valid;
                self.asking[s.index] = false;
                changed = true;
            }
        }
        if changed {
            self.commit(d)?;
        }
        Ok(())
    }
    pub fn body_tag(&self, slot: SlotRef) -> BodyTag {
        BodyTag {
            height: self.d().height,
            header: slot.header,
            generation: self.d().body_generations[slot.index],
        }
    }
    pub fn validity(&mut self, tag: BodyTag, status: Status, sink: &mut impl Sink) -> Result<()> {
        let r = self.validity_inner(tag, status, sink);
        self.finish(r)
    }
    fn validity_inner(&mut self, tag: BodyTag, status: Status, sink: &mut impl Sink) -> Result<()> {
        self.check()?;
        if tag.height != self.d().height {
            return Err(Error::Stale);
        }
        let found = [self.d().slot, self.d().pending.map(|p| p.proposal)]
            .into_iter()
            .flatten()
            .find(|s| {
                s.header == tag.header && self.d().body_generations[s.index] == tag.generation
            })
            .ok_or(Error::Stale)?;
        // Only Valid is final. An Invalid ("no") answer may later become Valid
        // when the host is asked again (for example once a missing block has
        // arrived); a Valid body can never become Invalid.
        let old = self.d().statuses[found.index];
        if old == Status::Valid && status != Status::Valid {
            return Err(Error::Invalid);
        }
        // This is the answer the propose step votes on (drive below).
        self.asking[found.index] = false;
        if old != status {
            let mut d = self.d().clone();
            d.statuses[found.index] = status;
            self.commit(d)?;
        }
        self.drive(sink)
    }
    fn arm(&mut self, index: usize) -> Result<bool> {
        if self.d().timers[index].active {
            return Ok(false);
        }
        let prior = self.before_timers();
        let mut d = self.d().clone();
        d.timers[index] = Timer {
            active: true,
            remaining: self.c().timeouts.at(index, d.round)?,
            height: d.height,
            round: d.round,
        };
        self.commit(d)?;
        self.observe_timers("Arm", prior, index as u64);
        Ok(true)
    }
    fn expired(&self, index: usize) -> bool {
        self.d().timers[index].active && self.d().timers[index].remaining == 0
    }
    /// Whether the host withholds this node's vote for the round's proposal at
    /// this moment (`Sink::votes_for`). An observer signs nothing and asks nothing.
    fn withholds(&self, sink: &mut impl Sink) -> bool {
        self.me != usize::MAX
            && self
                .d()
                .slot
                .is_some_and(|s| {
                    let approved = sink.votes_for(self.proposal(s));
                    self.observe_approval(s, approved);
                    !approved
                })
    }
    /// Whether `drive` would act on Tendermint's line 36 now: the round's
    /// proposal is valid, holds a quorum of prevotes and is not this round's
    /// valid value yet. It repeats the guard of that branch, which `drive`
    /// leaves untouched; `votes_for_a_value_only_on_a_yes` holds the two together.
    fn polka_due(&self, step: Step) -> bool {
        step != Step::Propose
            && self.d().slot.is_some_and(|s| {
                let id = self.proposal(s).header.content.id;
                self.d().statuses[s.index] == Status::Valid
                    && self
                        .c()
                        .quorum(self.row_weight(VoteKind::Prevote, Some(Some(id))))
                    && self.d().valid_round != Some(self.d().round)
            })
    }
    fn decide_output(&mut self, sink: &mut impl Sink) -> Result<()> {
        self.publication_checkpoint()?;
        let p = self.d().pending.expect("decided package");
        self.observe_decision(p);
        sink.decided(
            self.d().height,
            self.proposal(p.proposal),
            self.group(p.certificate),
        );
        Ok(())
    }
    pub(super) fn drive(&mut self, sink: &mut impl Sink) -> Result<()> {
        loop {
            if self.d().step == Step::Decided {
                return Ok(());
            }
            if let Some(p) = self.d().pending {
                if self.d().statuses[p.proposal.index] == Status::Valid {
                    let mut d = self.d().clone();
                    d.step = Step::Decided;
                    self.commit(d)?;
                    self.acquiring = false;
                    self.decide_output(sink)?;
                    return Ok(());
                }
            }
            if let Some(s) = self.d().slot {
                let id = self.proposal(s).header.content.id;
                if self
                    .c()
                    .quorum(self.row_weight(VoteKind::Precommit, Some(Some(id))))
                    && self.d().pending.is_none()
                {
                    let region = self.stage_selected(
                        CertKind::Decision {
                            round: self.d().round,
                            id,
                        },
                        Selection::Pc(Some(Some(id))),
                    )?;
                    let mut d = self.d().clone();
                    d.pending = Some(Certified {
                        proposal: s,
                        certificate: region,
                    });
                    self.commit(d)?;
                    continue;
                }
            }
            if self.d().step == Step::PreRound {
                if self.d().height_remaining == 0 {
                    self.start(0, None, true, sink)?;
                    continue;
                }
                return Ok(());
            }
            self.request_proposal(sink)?;
            if self.d().step == Step::Propose
                && self.d().vc.is_some()
                && self.c().proposer(self.d().height, self.d().round) == self.me
                && self.d().proposal_intent.is_none()
                && self.own_current(VoteKind::Prevote).is_none()
            {
                let tag = ProposalTag {
                    height: self.d().height,
                    round: self.d().round,
                };
                self.supply_inner(tag, &[], Status::Valid, sink)?;
                continue;
            }
            let step = self.d().step;
            if step == Step::Propose {
                if self.c().quorum(self.row_weight(VoteKind::Prevote, None)) {
                    self.arm(1)?;
                }
                // Rule 6 takes precedence even when the first host check is
                // outstanding. A late answer may still enable a precommit.
                if self.expired(0) || self.expired(1) {
                    self.vote(VoteKind::Prevote, None, sink)?;
                    continue;
                }
                let choice = self.d().slot.and_then(|s| {
                    let p = self.proposal(s).header.content;
                    if self.asking[s.index] {
                        // The host check this body's install started is in
                        // flight; its answer casts the vote (validity below).
                        return None;
                    }
                    match self.d().statuses[s.index] {
                        // "No", whatever the reason: prevote nil at once (lines
                        // 22/28), and do not wait. Not final: the body is
                        // asked again and lines 36/49 use a later Valid.
                        Status::Invalid => Some(None),
                        Status::Valid => {
                            if p.valid_round.is_some() && !self.d().justified {
                                return None;
                            }
                            let allowed = if let Some(vr) = p.valid_round {
                                (self.d().locked_round.is_none_or(|lr| lr <= vr)
                                    || self.d().locked_id == Some(p.id))
                            } else {
                                self.d().locked_round.is_none() || self.d().locked_id == Some(p.id)
                            };
                            Some(allowed.then_some(p.id))
                        }
                    }
                });
                if let Some(id) = choice {
                    // A proposal the node does not vote for yet stays unanswered
                    // (`Sink::votes_for`): the deadline forces nil unless a
                    // later pass finds the node voting for it.
                    if id.is_none() || !self.withholds(sink) {
                        self.vote(VoteKind::Prevote, id, sink)?;
                        continue;
                    }
                }
            }
            // Line 36 as a whole waits on the node voting for the proposal, the
            // valid value too: a node that took a value it does not vote for as
            // valid would propose it again. The prevote timeout below precommits
            // nil meanwhile. The branch itself stays as the formal checks extract
            // it, so the wait is a guard in front of it.
            if self.polka_due(step) && self.withholds(sink) {
            } else if matches!(step, Step::Prevote | Step::Precommit) {
                if let Some(s) = self.d().slot {
                    let id = self.proposal(s).header.content.id;
                    if self.d().statuses[s.index] == Status::Valid
                        && self
                            .c()
                            .quorum(self.row_weight(VoteKind::Prevote, Some(Some(id))))
                        && self.d().valid_round != Some(self.d().round)
                    {
                        let region = self.stage_selected(
                            CertKind::Polka {
                                round: self.d().round,
                                id,
                            },
                            Selection::Pv(Some(id)),
                        )?;
                        let mut d = self.d().clone();
                        d.vc = Some(Certified {
                            proposal: s,
                            certificate: region,
                        });
                        d.valid_round = Some(d.round);
                        if step == Step::Prevote {
                            d.locked_round = Some(d.round);
                            d.locked_id = Some(id);
                            d.step = Step::Precommit;
                            if self.me != usize::MAX {
                                d.intents[2] = Some(VoteContent {
                                    height: d.height,
                                    round: d.round,
                                    kind: VoteKind::Precommit,
                                    id: Some(id),
                                    signer: self.me as u32,
                                });
                            }
                        }
                        self.commit(d)?;
                        if step == Step::Prevote {
                            self.materialize(VoteKind::Precommit, sink)?;
                            self.emit_vote(VoteKind::Precommit, Target::All, sink)?;
                        }
                        continue;
                    }
                }
            }
            if step == Step::Prevote {
                if self.c().quorum(self.row_weight(VoteKind::Prevote, None)) && self.arm(2)? {
                    self.emit_vote(VoteKind::Prevote, Target::All, sink)?;
                }
                if self
                    .c()
                    .quorum(self.row_weight(VoteKind::Prevote, Some(None)))
                    || self.expired(2)
                {
                    self.vote(VoteKind::Precommit, None, sink)?;
                    continue;
                }
            }
            if self.c().quorum(self.row_weight(VoteKind::Precommit, None)) {
                self.arm(3)?;
            }
            if self.expired(3) && self.c().quorum(self.row_weight(VoteKind::Precommit, None)) {
                let r = self.d().round;
                let region =
                    self.stage_selected(CertKind::Timeout { round: r }, Selection::Pc(None))?;
                self.start(
                    r.checked_add(1).ok_or(Error::Exhausted)?,
                    Some(region),
                    false,
                    sink,
                )?;
                continue;
            }
            self.observe_stable();
            return Ok(());
        }
    }
    fn periodic(&mut self, sink: &mut impl Sink) -> Result<()> {
        self.publication_checkpoint()?;
        if self.d().step == Step::Decided {
            if self.emission == Emission::Guided {
                return Ok(());
            }
            let p = self.d().pending.unwrap();
            let groups = [self.group(p.certificate)];
            sink.send(
                Target::All,
                Frame {
                    message: Message::Dec,
                    outer: None,
                    proposal: Some(self.proposal(p.proposal)),
                    groups: &groups,
                },
            );
            return Ok(());
        }
        if self.d().step != Step::PreRound {
            self.emit_replay(VoteKind::Enter, sink)?;
            self.emit_proposal(Target::All, sink)?;
            self.emit_replay(VoteKind::Prevote, sink)?;
            self.emit_replay(VoteKind::Precommit, sink)?;
        }
        for (i, s) in [self.d().slot, self.d().pending.map(|p| p.proposal)]
            .into_iter()
            .enumerate()
        {
            if let Some(s) = s {
                // Ask again for every retained body that is not Valid yet
                // ("no"). At most one per retained ref per tick.
                if self.d().statuses[s.index] != Status::Valid
                    && !(i == 1 && self.d().slot == Some(s))
                {
                    sink.retry(self.body_tag(s), self.proposal(s));
                }
            }
        }
        Ok(())
    }
    pub fn elapse(&mut self, online: u64, sink: &mut impl Sink) -> Result<()> {
        let r = self.elapse_inner(online, sink);
        self.finish(r)
    }
    /// Runtime-only elapsed time for a Guided sink that retains the latest own
    /// vote of each kind and deduplicates body retries until the next exchange.
    /// Consume all online time at every consensus deadline, but collapse repeated
    /// rho-only replays between deadlines. Publication/signing writes still run
    /// synchronously; the public reference `elapse` keeps every individual tick.
    pub(super) fn elapse_coalesced(&mut self, online: u64, sink: &mut impl Sink) -> Result<()> {
        let r = self.elapse_coalesced_inner(online, sink);
        self.finish(r)
    }
    fn elapse_coalesced_inner(&mut self, mut online: u64, sink: &mut impl Sink) -> Result<()> {
        self.check()?;
        if self.emission != Emission::Guided {
            return Err(Error::Invalid);
        }
        self.drive(sink)?;
        while online > 0 {
            // Only consensus deadlines split the elapsed interval. In particular,
            // do not replay storage wall time once for each missed rho tick.
            let mut delta = online;
            if self.d().step == Step::PreRound {
                delta = delta.min(self.d().height_remaining);
            } else if self.d().step != Step::Decided {
                for t in self.d().timers {
                    if t.active && t.remaining > 0 {
                        delta = delta.min(t.remaining);
                    }
                }
            }
            let grid = self.d().grid_remaining;
            let crossed = delta >= grid;
            let remainder = if crossed {
                (delta - grid) % self.c().rho
            } else {
                0
            };
            let mut d = self.d().clone();
            // rho is nonzero. Subtract before taking the remainder, avoiding a
            // multiplication/addition overflow even for the full u64 interval.
            // grid == 0 is a valid reference crash cut awaiting its rho replay.
            d.grid_remaining = if crossed {
                self.c().rho - remainder
            } else {
                grid - delta
            };
            if d.step == Step::PreRound {
                d.height_remaining -= delta;
            } else if d.step != Step::Decided {
                for t in &mut d.timers {
                    if t.active {
                        t.remaining = t.remaining.saturating_sub(delta);
                    }
                }
            }
            self.commit_progress(d, delta)?;
            online -= delta;
            // A strictly earlier grid tick belongs to the pre-deadline state.
            // Keep it even when another tick coincides with the deadline: a round
            // transition may retire a vote or retry without overwriting its event.
            if delta > grid {
                self.periodic(sink)?;
            }
            if self.d().step == Step::PreRound && self.d().height_remaining == 0 {
                self.start(0, None, true, sink)?;
            }
            self.drive(sink)?;
            // The reference drives consensus before a coincident rho replay.
            if crossed && remainder == 0 {
                self.periodic(sink)?;
            }
        }
        Ok(())
    }
    fn elapse_inner(&mut self, mut online: u64, sink: &mut impl Sink) -> Result<()> {
        self.check()?;
        self.drive(sink)?;
        while online > 0 {
            let mut delta = online.min(self.d().grid_remaining);
            if self.d().step == Step::PreRound {
                delta = delta.min(self.d().height_remaining);
            } else if self.d().step != Step::Decided {
                for t in self.d().timers {
                    if t.active && t.remaining > 0 {
                        delta = delta.min(t.remaining);
                    }
                }
            }
            let mut d = self.d().clone();
            d.grid_remaining = d.grid_remaining.saturating_sub(delta);
            if d.step == Step::PreRound {
                d.height_remaining = d.height_remaining.saturating_sub(delta);
            } else if d.step != Step::Decided {
                for t in &mut d.timers {
                    if t.active {
                        t.remaining = t.remaining.saturating_sub(delta);
                    }
                }
            }
            self.commit_progress(d, delta)?;
            online -= delta;
            if self.d().step == Step::PreRound && self.d().height_remaining == 0 {
                self.start(0, None, true, sink)?;
            }
            self.drive(sink)?;
            if self.d().grid_remaining == 0 {
                let mut d = self.d().clone();
                d.grid_remaining = self.c().rho;
                self.commit_progress(d, 0)?;
                self.periodic(sink)?;
            }
        }
        Ok(())
    }
    pub fn recover(store: S, key: impl Into<HotKeys>, sink: &mut impl Sink) -> Result<Self> {
        Self::recover_with_emission(store, key, Emission::Reference, sink)
    }
    /// Recover with the emission policy selected BEFORE any recovery output,
    /// so a guided node never leaks a complete frame while restarting.
    pub fn recover_with_emission(
        store: S,
        key: impl Into<HotKeys>,
        emission: Emission,
        sink: &mut impl Sink,
    ) -> Result<Self> {
        let mut e = Self::attach(store, key.into())?;
        e.emission = emission;
        let r = e.recover_inner(sink);
        e.finish(r)?;
        Ok(e)
    }
    fn recover_inner(&mut self, sink: &mut impl Sink) -> Result<()> {
        self.check()?;
        if self.d().config != self.c().hash {
            return Err(Error::Corrupt);
        }
        let c = self.c();
        if Config::build(
            c.domain,
            c.members.clone(),
            c.max_body,
            c.rho,
            c.timeouts,
            c.crosslink,
        )?
        .hash
            != c.hash
        {
            return Err(Error::Corrupt);
        }
        self.validate_descriptor()?;
        // Check each physical pair once, even when no live role names it
        // or several roles share the same exact proposal.
        for i in 0..3 {
            if self
                .store
                .header(i)
                .is_some_and(|h| !matches_body(&self.store, i, h))
            {
                return Err(Error::Corrupt);
            }
        }
        observe::signing_image("Restore", &self.store);
        for s in [
            self.d().slot,
            self.d().vc.map(|v| v.proposal),
            self.d().pending.map(|p| p.proposal),
        ]
        .into_iter()
        .flatten()
        {
            if s.index >= 3 {
                return Err(Error::Corrupt);
            }
            let h = self.store.header(s.index).ok_or(Error::Corrupt)?;
            if h.identity(self.c()) != s.header {
                return Err(Error::Corrupt);
            }
        }
        for r in [
            self.d().entry,
            self.d().vc.map(|v| v.certificate),
            self.d().pending.map(|p| p.certificate),
        ]
        .into_iter()
        .flatten()
        {
            if r.index >= 4 {
                return Err(Error::Corrupt);
            }
            let h = self.store.region_header(r.index).ok_or(Error::Corrupt)?;
            let g = self.group(r);
            if !self.group_valid(g) || h.count != g.votes.len() {
                return Err(Error::Corrupt);
            }
            let mut hash = region_hasher(h.kind);
            for v in g.votes.iter() {
                hash_vote(&mut hash, v);
            }
            if *hash.finalize().as_bytes() != h.digest || h.digest != r.digest {
                return Err(Error::Corrupt);
            }
        }
        if let Some(s) = self.d().slot {
            if self.proposal(s).header.content.round != self.d().round {
                return Err(Error::Corrupt);
            }
        }
        if let Some(vc) = self.d().vc {
            let h = self.proposal(vc.proposal).header.content;
            if self.d().valid_round != Some(h.round)
                || self.d().statuses[vc.proposal.index] != Status::Valid
                || self.group(vc.certificate).kind
                    != (CertKind::Polka {
                        round: h.round,
                        id: h.id,
                    })
            {
                return Err(Error::Corrupt);
            }
        } else if self.d().valid_round.is_some() {
            return Err(Error::Corrupt);
        }
        if let Some(p) = self.d().pending {
            let h = self.proposal(p.proposal).header.content;
            if self.group(p.certificate).kind
                != (CertKind::Decision {
                    round: h.round,
                    id: h.id,
                })
            {
                return Err(Error::Corrupt);
            }
        }
        self.observe_retention("Restore", None);
        self.clear_volatile();
        self.clear_rx();
        if self.d().step == Step::Decided {
            if self.d().pending.is_none() {
                return Err(Error::Corrupt);
            }
            self.decide_output(sink)?;
            return Ok(());
        }
        if self.d().step != Step::PreRound {
            self.complete_proposal(sink)?;
            for k in [VoteKind::Enter, VoteKind::Prevote, VoteKind::Precommit] {
                self.materialize(k, sink)?;
            }
            for k in [VoteKind::Prevote, VoteKind::Precommit] {
                if let Some(v) = self.own_current(k).cloned() {
                    if !v.verify(self.c()) || v.content.signer as usize != self.me {
                        return Err(Error::Corrupt);
                    }
                    self.insert_own(v);
                    let mut d = self.d().clone();
                    if k == VoteKind::Precommit {
                        d.step = Step::Precommit;
                    } else if d.step == Step::Propose {
                        d.step = Step::Prevote;
                    }
                    self.commit(d)?;
                }
            }
            let mut d = self.d().clone();
            for t in &mut d.timers {
                if t.height != d.height || t.round != d.round {
                    *t = Timer::off(d.height, d.round);
                }
            }
            if d.step == Step::Propose && !d.timers[0].active {
                d.timers[0] = Timer {
                    active: true,
                    remaining: self.c().timeouts.at(0, d.round)?,
                    height: d.height,
                    round: d.round,
                };
            }
            self.commit(d)?;
            self.request_proposal(sink)?;
            for k in [VoteKind::Enter, VoteKind::Prevote, VoteKind::Precommit] {
                self.emit_replay(k, sink)?;
            }
            self.emit_proposal(Target::All, sink)?;
        }
        self.drive(sink)
    }
}
