//! Exact canonical persistence and wire effects for a fixed deterministic input script.
//! Run in separate processes to compare production tracing enabled and disabled.
use super::*;
use durable::{DurableStore, Limits};
use std::{cell::RefCell, rc::Rc};
const LIMITS: Limits = Limits {
    max_members: 4,
    max_body: 1024,
};
#[derive(Clone, Default)]
struct Capture(Rc<RefCell<Vec<u8>>>);
impl Capture {
    fn record(&self, kind: u8, bytes: &[u8]) {
        let mut out = self.0.borrow_mut();
        out.push(kind);
        out.extend_from_slice(&u64::try_from(bytes.len()).unwrap().to_le_bytes());
        out.extend_from_slice(bytes);
    }
}
struct Backend {
    bytes: Option<Vec<u8>>,
    capture: Capture,
}

fn value(id: Option<Id>) -> String {
    id.map_or_else(|| "-".into(), hex::encode)
}

fn choice(vote: VoteContent) -> String {
    let phase = match vote.kind {
        VoteKind::Enter => 'E',
        VoteKind::Prevote => 'V',
        VoteKind::Precommit => 'C',
    };
    format!(
        "{}:{}:{phase}:{}:{}",
        vote.height,
        vote.round,
        vote.signer,
        value(vote.id),
    )
}

fn signed(vote: &Vote) -> String {
    format!(
        "{}:{}",
        choice(vote.content),
        blake3::hash(vote.signature.as_bytes())
    )
}

fn proposal_identity(proposal: Proposal<'_>) -> String {
    let header = proposal.header.content;
    let prior = header
        .valid_round
        .map_or_else(|| "-".into(), |r| r.to_string());
    format!(
        "{}:{}:{}:{prior}:{}:{}",
        header.height,
        header.round,
        header.signer,
        hex::encode(header.id),
        hex::encode(body_id(proposal.body)),
    )
}

impl AtomicBlockStore for Backend {
    fn block_size(&self) -> usize {
        durable::image_size(LIMITS).unwrap()
    }
    fn load(&mut self, out: &mut [u8]) -> Result<bool> {
        if let Some(bytes) = &self.bytes {
            out.copy_from_slice(bytes);
            Ok(true)
        } else {
            Ok(false)
        }
    }
    fn replace(&mut self, next: &[u8]) -> Result<()> {
        self.capture.record(0x10, next);
        self.bytes = Some(next.to_vec());
        // Reopen the installed backend bytes. The production signing probe
        // reads the working store, not this independently decoded image.
        let installed = DurableStore::open(
            Backend {
                bytes: self.bytes.clone(),
                capture: Capture::default(),
            },
            LIMITS,
        )?;
        let descriptor = installed.descriptor().expect("installed descriptor");
        let round = descriptor
            .locked_round
            .map_or_else(|| "-".into(), |r| r.to_string());
        let intents = descriptor
            .intents
            .iter()
            .flatten()
            .copied()
            .map(choice)
            .collect::<Vec<_>>();
        let own = [VoteKind::Enter, VoteKind::Prevote, VoteKind::Precommit]
            .into_iter()
            .filter_map(|k| installed.own(k))
            .filter(|v| {
                (v.content.height, v.content.round) == (descriptor.height, descriptor.round)
            })
            .map(signed)
            .collect::<Vec<_>>();
        let tokens = |values: Vec<String>| {
            if values.is_empty() {
                "-".into()
            } else {
                values.join(",")
            }
        };
        self.capture.record(
            0x11,
            format!(
                "{} {} {} {round}:{} {} {}",
                hex::encode(descriptor.config),
                descriptor.height,
                descriptor.round,
                value(descriptor.locked_id),
                tokens(intents),
                tokens(own),
            )
            .as_bytes(),
        );
        Ok(())
    }
}
struct Output {
    capture: Capture,
    sends: usize,
    queries: usize,
    decisions: usize,
}
fn encoded(frame: Frame<'_>) -> Vec<u8> {
    let limits = wire::Limits {
        max_members: 4,
        max_body: 1024,
    };
    let bytes = wire::encode_frame(frame, None, limits).unwrap();
    let decoded = wire::decode_frame(&bytes, limits).unwrap();
    decoded.with_frame(|round_trip| {
        assert_eq!(wire::encode_frame(round_trip, None, limits).unwrap(), bytes);
    });
    bytes
}
impl Sink for Output {
    fn with_signing_permit<T>(
        &self,
        kind: Option<VoteKind>,
        sign: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        self.capture.record(
            0x20,
            &[kind.map_or(3, |k| u8::try_from(k.index()).unwrap())],
        );
        let signed = sign()?;
        self.capture.record(0x21, &[]);
        Ok(signed)
    }
    fn send(&mut self, target: Target, frame: Frame<'_>) {
        // Cross-check Publish probes against every outgoing vote, including retransmissions.
        if let Some(vote) = frame.outer.filter(|v| v.content.kind != VoteKind::Enter) {
            self.capture.record(0x31, signed(vote).as_bytes());
        }
        let mut bytes = match target {
            Target::All => vec![0],
            Target::Peer(i) => {
                let mut b = vec![1];
                b.extend_from_slice(&i.to_le_bytes());
                b
            }
        };
        bytes.extend_from_slice(&encoded(frame));
        self.capture.record(0x30, &bytes);
        self.sends += 1;
    }
    fn decided(&mut self, height: BftHeight64, proposal: Proposal<'_>, certificate: Group<'_>) {
        assert_eq!(height, proposal.header.content.height);
        assert_eq!(proposal.header.content.id, body_id(proposal.body));
        assert!(matches!(certificate.kind, CertKind::Decision { round, id }
            if round == proposal.header.content.round && id == proposal.header.content.id));
        let signers: std::collections::HashSet<_> = certificate
            .votes
            .iter()
            .map(|vote| {
                assert_eq!(vote.content.height, height);
                assert_eq!(vote.content.round, proposal.header.content.round);
                assert_eq!(vote.content.kind, VoteKind::Precommit);
                assert_eq!(vote.content.id, Some(proposal.header.content.id));
                vote.content.signer
            })
            .collect();
        assert_eq!(signers.len(), certificate.votes.len());
        assert!(
            signers.len() >= 3,
            "the four equal seats need three distinct precommits"
        );
        let mut bytes = height.0.to_le_bytes().to_vec();
        bytes.extend_from_slice(&encoded(Frame {
            message: Message::Dec,
            outer: None,
            proposal: Some(proposal),
            groups: &[certificate],
        }));
        self.capture.record(0x50, &bytes);
        // Cross-check the decision probe against the actual callback arguments.
        let mut summary = height.0.to_le_bytes().to_vec();
        summary.extend_from_slice(&proposal.header.content.round.to_le_bytes());
        summary.extend_from_slice(&proposal.header.content.id);
        summary.push(u8::try_from(certificate.votes.len()).unwrap());
        for vote in certificate.votes.iter() {
            summary.extend_from_slice(&vote.content.signer.to_le_bytes());
        }
        self.capture.record(0x51, &summary);
        let ballot_choices = certificate
            .votes
            .iter()
            .map(|v| choice(v.content))
            .collect::<Vec<_>>()
            .join(",");
        self.capture.record(
            0x52,
            format!(
                "{}/C:{round}:{}/{ballot_choices}",
                proposal_identity(proposal),
                hex::encode(proposal.header.content.id),
                round = proposal.header.content.round,
            )
            .as_bytes(),
        );
        self.decisions += 1;
    }
    fn acquire(&mut self, tag: ProposalTag) {
        let mut bytes = tag.height.0.to_le_bytes().to_vec();
        bytes.extend_from_slice(&tag.round.to_le_bytes());
        self.capture.record(0x40, &bytes);
    }
    fn retry(&mut self, tag: BodyTag, p: Proposal<'_>) {
        let mut bytes = tag.height.0.to_le_bytes().to_vec();
        bytes.extend_from_slice(&tag.header);
        bytes.extend_from_slice(&tag.generation.to_le_bytes());
        bytes.extend_from_slice(&encoded(ordinary(None, Some(p), &[])));
        self.capture.record(0x41, &bytes);
    }
    fn votes_for(&mut self, p: Proposal<'_>) -> bool {
        self.capture
            .record(0x42, &encoded(ordinary(None, Some(p), &[])));
        self.capture.record(0x43, proposal_identity(p).as_bytes());
        self.queries += 1;
        true
    }
}
// Exhaustive field pattern makes additions to Engine require a capture decision.
// The secret key is excluded. Cache internals are not consensus state.
fn state(e: &Engine<DurableStore<Backend>>, capture: &Capture) {
    let Engine {
        emission,
        store,
        key: _,
        me,
        active,
        pv,
        pc,
        replied,
        selected,
        group_ok,
        outer_ok,
        rx_positions,
        rx_refused,
        rx_weights,
        acquiring,
        asking,
    } = e;
    let (image, flags) = store.test_working_state().unwrap();
    capture.record(0x60, &image);
    capture.record(0x64, &flags.map(u8::from));
    let mut scalar = vec![
        match emission {
            Emission::Reference => 0,
            Emission::CompactLive => 1,
            Emission::Guided => 2,
        },
        u8::from(*active),
        u8::from(*outer_ok),
        u8::from(*acquiring),
    ];
    fn index(bytes: &mut Vec<u8>, value: Option<usize>) {
        bytes.push(u8::from(value.is_some()));
        if let Some(v) = value {
            bytes.extend_from_slice(&u32::try_from(v).unwrap().to_le_bytes());
        }
    }
    index(&mut scalar, (*me != usize::MAX).then_some(*me));
    for rows in [
        replied.as_slice(),
        group_ok.as_slice(),
        asking.as_slice(),
        rx_refused.as_slice(),
    ] {
        scalar.extend_from_slice(&u32::try_from(rows.len()).unwrap().to_le_bytes());
        scalar.extend(rows.iter().map(|v| u8::from(*v)));
    }
    scalar.extend_from_slice(&u32::try_from(selected.len()).unwrap().to_le_bytes());
    for v in selected {
        index(&mut scalar, *v);
    }
    scalar.extend_from_slice(&u32::try_from(rx_positions.len()).unwrap().to_le_bytes());
    for (group, row) in rx_positions {
        scalar.extend_from_slice(&u32::try_from(*group).unwrap().to_le_bytes());
        scalar.extend_from_slice(&u32::try_from(*row).unwrap().to_le_bytes());
    }
    scalar.extend_from_slice(&u32::try_from(rx_weights.len()).unwrap().to_le_bytes());
    for weight in rx_weights {
        scalar.extend_from_slice(&weight.to_le_bytes());
    }
    capture.record(0x61, &scalar);
    for (kind, rows) in [(VoteKind::Prevote, pv), (VoteKind::Precommit, pc)] {
        for (i, vote) in rows.iter().enumerate() {
            let mut bytes = vec![u8::try_from(kind.index()).unwrap()];
            bytes.extend_from_slice(&u32::try_from(i).unwrap().to_le_bytes());
            bytes.push(u8::from(vote.is_some()));
            if let Some(v) = vote {
                bytes.extend_from_slice(&encoded(ordinary(Some(v), None, &[])));
            }
            capture.record(0x62, &bytes);
        }
    }
}
fn replay(emission: Emission, capture: Capture) {
    let c = config([1; 4]);
    let backend = Backend {
        bytes: None,
        capture: capture.clone(),
    };
    let store = DurableStore::open_buffered(backend, LIMITS).unwrap();
    let mut e = Engine::boot(store, keys()[3].clone(), c.clone()).unwrap();
    e.set_emission(emission);
    let mut out = Output {
        capture: capture.clone(),
        sends: 0,
        queries: 0,
        decisions: 0,
    };
    e.init(&c, BftHeight64(4), 0, &mut out).unwrap();
    state(&e, &capture);
    let h = header(&c, 0, None, b"pilot");
    for signer in [0, 1, 2] {
        let v = vote(&c, signer, 0, VoteKind::Prevote, Some(h.content.id));
        e.receive(ordinary(Some(&v), None, &[]), None, &mut out)
            .unwrap();
        state(&e, &capture);
    }
    e.receive(
        ordinary(
            None,
            Some(Proposal {
                header: &h,
                body: b"pilot",
            }),
            &[],
        ),
        None,
        &mut out,
    )
    .unwrap();
    state(&e, &capture);
    e.elapse(c.timeouts.prevote, &mut out).unwrap();
    state(&e, &capture);
    assert_eq!(e.own_current(VoteKind::Prevote).unwrap().content.id, None);
    let tag = e.body_tag(e.d().slot.unwrap());
    e.validity(tag, Status::Valid, &mut out).unwrap();
    state(&e, &capture);
    assert_eq!(
        e.own_current(VoteKind::Precommit).unwrap().content.id,
        Some(h.content.id)
    );
    for signer in [0, 1] {
        let v = vote(&c, signer, 0, VoteKind::Precommit, Some(h.content.id));
        e.receive(ordinary(Some(&v), None, &[]), None, &mut out)
            .unwrap();
        state(&e, &capture);
    }
    assert_eq!(out.decisions, 1);
    assert!(out.sends >= 3 && out.queries > 0);
    assert_eq!(e.d().step, Step::Decided);
    assert_eq!(e.d().locked_id, Some(h.content.id));
    e.checkpoint().unwrap();
    state(&e, &capture);
    let backend = e.into_storage().into_backend();
    capture.record(0x63, backend.bytes.as_ref().unwrap());
    eprintln!(
        "P108 {emission:?}: {} sends, {} approvals, {} decision",
        out.sends, out.queries, out.decisions
    );
}
#[test]
fn canonical_replay_capture_is_independent_of_tracing() {
    let capture = Capture::default();
    capture.record(0, b"P108 component replay v6: three emission modes");
    for emission in [Emission::Reference, Emission::CompactLive, Emission::Guided] {
        replay(emission, capture.clone());
    }
    let bytes = capture.0.borrow();
    if let Some(path) = std::env::var_os("P108_CAPTURE") {
        std::fs::write(path, &*bytes).unwrap();
    }
    eprintln!(
        "P108 canonical replay: {} bytes, digest {}",
        bytes.len(),
        blake3::hash(&bytes)
    );
}
