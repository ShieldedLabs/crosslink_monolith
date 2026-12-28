//! Crash the real buffered signer while retaining only the last complete backend image.
use super::*;
use durable::{DurableStore, Limits};
use network_trace::signing::record;
use std::{
    cell::{Cell, RefCell},
    io::Write,
    rc::Rc,
};

const LIMITS: Limits = Limits {
    max_members: 4,
    max_body: 1024,
};

thread_local! {
    // The test runs each case on this thread. Keep the independent witness
    // even when the production recorder is disabled or drops a write.
    static MANIFEST: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn witness(row: impl FnOnce() -> String) {
    MANIFEST.with_borrow_mut(|capture| {
        if let Some(capture) = capture {
            let text = row();
            capture.push_str(&text);
            capture.push('\n');
            record(|| text);
        } else {
            record(row);
        }
    });
}

fn value(id: Option<Id>) -> String {
    id.map_or_else(|| "-".into(), hex::encode)
}

fn phase(kind: VoteKind) -> Option<char> {
    match kind {
        VoteKind::Enter => None,
        VoteKind::Prevote => Some('V'),
        VoteKind::Precommit => Some('C'),
    }
}

fn vote_identity(vote: VoteContent) -> String {
    let phase = phase(vote.kind).expect("vote has a signing observation");
    format!(
        "{}:{}:{phase}:{}:{}",
        vote.height,
        vote.round,
        vote.signer,
        value(vote.id),
    )
}

fn signature_identity(vote: &Vote) -> String {
    format!(
        "{}:{}",
        vote_identity(vote.content),
        blake3::hash(vote.signature.as_bytes()),
    )
}

/// The witness reads the installed bytes and uses no production observation
/// helpers. A change to the probe's field selection cannot change this row.
fn checkpoint_witness(label: &str, image: &impl Storage) {
    let descriptor = image.descriptor().expect("writing a descriptor");
    witness(|| {
        let lock = descriptor
            .locked_round
            .map_or_else(|| "-".into(), |n| n.to_string());
        let phases = [VoteKind::Prevote, VoteKind::Precommit];
        let intents = phases
            .iter()
            .filter_map(|k| descriptor.intents[k.index()])
            .map(vote_identity);
        let own = phases
            .iter()
            .filter_map(|k| image.own(*k))
            .filter(|v| {
                (v.content.height, v.content.round) == (descriptor.height, descriptor.round)
            })
            .map(signature_identity);
        fn tokens(values: impl Iterator<Item = String>) -> String {
            let text = values.collect::<Vec<_>>().join(",");
            if text.is_empty() { "-".into() } else { text }
        }
        format!(
            "{label} {} {} {} {lock}:{} {} {}",
            hex::encode(descriptor.config),
            descriptor.height,
            descriptor.round,
            value(descriptor.locked_id),
            tokens(intents),
            tokens(own),
        )
    });
}

fn run_signer<T>(kind: Option<VoteKind>, sign: impl FnOnce() -> Result<T>) -> Result<T> {
    let signed = sign()?;
    if let Some(phase) = kind.and_then(phase) {
        witness(|| format!("SignerReturned {phase}"));
    }
    Ok(signed)
}

#[derive(Clone, Copy)]
enum FailAt {
    Intent(VoteKind),
    Signed(VoteKind),
    Position(u64, u64),
    SignedAt(VoteKind, u64, u64),
}

#[derive(Default)]
struct Disk {
    bytes: Option<Vec<u8>>,
    fail_write: Option<FailAt>,
    apply_on_error: bool,
    failed: Rc<Cell<bool>>,
}

impl AtomicBlockStore for Disk {
    fn block_size(&self) -> usize {
        durable::image_size(LIMITS).unwrap()
    }
    fn load(&mut self, target: &mut [u8]) -> Result<bool> {
        let Some(bytes) = &self.bytes else {
            return Ok(false);
        };
        target.copy_from_slice(bytes);
        Ok(true)
    }
    fn replace(&mut self, next: &[u8]) -> Result<()> {
        assert!(!self.failed.get(), "retried a failed backend");
        // Independently decode the bytes being installed. The production
        // checkpoint probe reads the working descriptor, not this copy.
        let candidate = Disk {
            bytes: Some(next.to_vec()),
            ..Disk::default()
        };
        let image = DurableStore::open_buffered(candidate, LIMITS)?;
        if let (Some(at), Some(d)) = (self.fail_write, image.descriptor()) {
            let fail = match at {
                FailAt::Intent(kind) => d.intents[kind.index()].is_some(),
                FailAt::Signed(kind) => image.own(kind).is_some(),
                FailAt::Position(h, r) => (d.height.0, d.round) == (h, r),
                FailAt::SignedAt(kind, h, r) => {
                    (d.height.0, d.round) == (h, r)
                        && image.own(kind).is_some_and(|vote| {
                            (vote.content.height.0, vote.content.round) == (h, r)
                        })
                }
            };
            if fail {
                // Only the backend knows whether the replacement landed.
                // The engine gets the same error in either case.
                if self.apply_on_error {
                    self.bytes = Some(next.to_vec());
                    checkpoint_witness("Applied", &image);
                } else {
                    witness(|| "Retained".into());
                }
                self.failed.set(true);
                self.fail_write = None;
                return Err(Error::Storage);
            }
        }
        self.bytes = Some(next.to_vec());
        checkpoint_witness("Installed", &image);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cut {
    BeforeWrite,
    IntentApplied, // The intent lands but the backend reports failure.
    BeforeSign,
    AfterSign,
    BeforePublish, // The signed record fails to persist.
    VoteApplied,   // The signed record lands but the backend reports failure.
    AfterPublish,  // A successful send, then a restart without another flush.
}

struct Interrupt {
    phase: VoteKind,
    cut: Cut,
    failed: Rc<Cell<bool>>,
    calls: Cell<usize>,
    sent: Vec<Vote>,
}

impl Sink for Interrupt {
    fn with_signing_permit<T>(
        &self,
        kind: Option<VoteKind>,
        sign: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        assert!(!self.failed.get(), "signer requested after a write error");
        if kind != Some(self.phase) {
            return run_signer(kind, sign);
        }
        assert_ne!(
            self.cut,
            Cut::BeforeWrite,
            "signer reached before durable authorization"
        );
        if self.cut != Cut::BeforeSign {
            let vote = run_signer(kind, sign)?;
            self.calls.set(self.calls.get() + 1);
            if self.cut != Cut::AfterSign {
                return Ok(vote);
            }
        }
        // Stop before write_own, even when the signer has already returned.
        Err(Error::Storage)
    }

    fn send(&mut self, _: Target, f: Frame<'_>) {
        assert!(!self.failed.get(), "sent a frame after a write error");
        if let Some(v) = f.outer {
            if phase(v.content.kind).is_some() {
                witness(|| format!("Handoff {}", signature_identity(v)));
            }
            if v.content.kind == self.phase {
                self.sent.push(v.clone());
            }
        }
    }
    fn decided(&mut self, _: BftHeight64, _: Proposal<'_>, _: Group<'_>) {
        panic!("unexpected decision")
    }
}

fn run(phase: VoteKind, nil: bool, cut: Cut, mode: Emission, weights: [u64; 4]) {
    let c = config(weights);
    let pair = c.quorum(weights[0]);
    witness(|| {
        if pair {
            return format!("Pair {mode:?}");
        }
        format!(
            "Case {phase:?} {} {cut:?} {mode:?}",
            if nil { "Nil" } else { "Block" }
        )
    });
    let id = (!nil).then(|| body_id(b"first"));
    let failed = Rc::new(Cell::new(false));
    let disk = Disk {
        bytes: None,
        fail_write: match cut {
            Cut::BeforeWrite | Cut::IntentApplied => Some(FailAt::Intent(phase)),
            Cut::BeforePublish | Cut::VoteApplied => Some(FailAt::Signed(phase)),
            _ => None,
        },
        apply_on_error: matches!(cut, Cut::IntentApplied | Cut::VoteApplied),
        failed: failed.clone(),
    };
    let write_error = disk.fail_write.is_some();
    let store = DurableStore::open_buffered(disk, LIMITS).unwrap();
    let mut engine = Engine::boot(store, keys()[0].clone(), c.clone()).unwrap();
    engine.set_emission(mode);
    let mut sink = Interrupt {
        phase,
        cut,
        failed,
        calls: Cell::new(0),
        sent: Vec::new(),
    };
    engine.init(&c, BftHeight64(4), 0, &mut sink).unwrap();
    let peer_status = engine.status().unwrap();
    let mut result = if nil {
        engine.elapse(30, &mut sink)
    } else {
        engine.supply_proposal(
            engine.proposal_tag().unwrap(),
            b"first",
            Status::Valid,
            &mut sink,
        )
    };
    if phase == VoteKind::Precommit {
        result.unwrap();
        for i in [1, 2] {
            let v = vote(&c, i, 0, VoteKind::Prevote, id);
            result = engine.receive(ordinary(Some(&v), None, &[]), None, &mut sink);
            if i == 1 {
                result.unwrap();
            }
        }
    }
    let published = cut == Cut::AfterPublish;
    if published {
        result.unwrap();
        // A timeout can coincide with a periodic replay.
        assert!(!sink.sent.is_empty());
        assert!(sink.sent.iter().all(|v| *v == sink.sent[0]));
    } else {
        assert_eq!(result, Err(Error::Storage));
        assert!(!engine.is_active());
        assert!(sink.sent.is_empty());
    }
    assert_eq!(
        sink.calls.get(),
        usize::from(!matches!(
            cut,
            Cut::BeforeWrite | Cut::IntentApplied | Cut::BeforeSign
        ))
    );
    assert_eq!(sink.failed.get(), write_error);
    if write_error {
        assert!(engine.storage().is_poisoned());
        assert_eq!(engine.checkpoint(), Err(Error::Inactive));
        assert_eq!(engine.publication_checkpoint(), Err(Error::Inactive));
        assert_eq!(engine.elapse(c.rho, &mut sink), Err(Error::Inactive));
        assert_eq!(
            engine.elapse_coalesced(c.rho, &mut sink),
            Err(Error::Inactive)
        );
        assert_eq!(
            engine.serve(1, &peer_status, &mut sink),
            Err(Error::Inactive)
        );
        let v = vote(&c, 3, 0, VoteKind::Prevote, id);
        assert_eq!(
            engine.receive(ordinary(Some(&v), None, &[]), None, &mut sink),
            Err(Error::Inactive)
        );
        witness(|| "Stopped".into());
    }
    witness(|| "Crash".into());
    let disk = engine.into_storage().into_backend();
    assert!(disk.fail_write.is_none());
    // A new process has only the stored bytes, with no injected fault.
    let disk = Disk {
        bytes: disk.bytes,
        ..Disk::default()
    };
    let reopened = disk.failed.clone();
    let store = DurableStore::open_buffered(disk, LIMITS).unwrap();
    let saved = store.descriptor().unwrap();
    let authorized = cut != Cut::BeforeWrite;
    assert_eq!(
        saved.intents[phase.index()].map(|v| v.id),
        authorized.then_some(id)
    );
    assert_eq!(
        saved.locked_id,
        if authorized && phase == VoteKind::Precommit {
            id
        } else {
            None
        }
    );
    if pair {
        assert!(saved.intents[VoteKind::Precommit.index()].is_none());
        assert!(store.own(VoteKind::Precommit).is_none());
    }
    let stored_vote = store.own(phase).cloned();
    assert_eq!(stored_vote.is_some(), published || cut == Cut::VoteApplied);
    // Allow the recovered signer to finish any pending choice.
    let mut out = Interrupt {
        phase,
        cut: Cut::AfterPublish,
        failed: reopened,
        calls: Cell::new(0),
        sent: Vec::new(),
    };
    let mut recovered =
        Engine::recover_with_emission(store, keys()[0].clone(), mode, &mut out).unwrap();
    if pair {
        // Recovery signs the pending nil prevote. Its weight alone triggers a
        // fresh nil precommit in the same call, without another peer event.
        let pc = recovered.own_current(VoteKind::Precommit).unwrap();
        assert_eq!(pc.content.id, None);
        assert!(pc.verify(&c));
    }
    if authorized {
        let v = recovered.own_current(phase).unwrap();
        assert_eq!(v.content.id, id);
        assert!(v.verify(&c));
        // A nil quorum also replays this prevote when arming the prevote timer.
        if pair {
            assert_eq!(out.sent, [v.clone(), v.clone()]);
        } else {
            assert_eq!(out.sent, [v.clone()]);
        }
        assert_eq!(out.calls.get(), usize::from(stored_vote.is_none()));
        if let Some(stored) = stored_vote {
            assert_eq!(*v, stored);
        }
        if published {
            assert_eq!(out.sent, [sink.sent[0].clone()]);
            // Check retransmission on the periodic grid and in a targeted reply.
            witness(|| "Periodic".into());
            recovered.elapse(c.rho, &mut out).unwrap();
            let sent = out.sent.len();
            assert!(sent > 1);
            witness(|| "Service".into());
            let mut peer = recovered.status().unwrap();
            peer.step = Step::Propose;
            peer.prevote_quorum = true;
            recovered.serve(1, &peer, &mut out).unwrap();
            assert_eq!(out.sent.len(), sent + 1);
            assert!(out.sent.iter().all(|v| *v == sink.sent[0]));
            assert_eq!(out.calls.get(), 0);
        }
        // Challenge the engine's intent guard directly, bypassing proposal selection.
        let other = Some(body_id(b"other"));
        assert_eq!(recovered.vote(phase, other, &mut out), Err(Error::Corrupt));
        if !nil {
            assert_eq!(recovered.vote(phase, None, &mut out), Err(Error::Corrupt));
        }
    }
    witness(|| "End".into());
}

// Use public inputs to enter rounds, including the actual jump evidence needed on recovery.
fn jump(engine: &mut Engine<impl Storage>, round: u64, sink: &mut impl Sink) -> Result<()> {
    let enter = vote(engine.c(), 1, round, VoteKind::Enter, None);
    let votes = [vote(engine.c(), 2, round, VoteKind::Prevote, None)];
    let groups = [Group {
        kind: CertKind::Row {
            round,
            kind: VoteKind::Prevote,
        },
        votes: Votes::Dense(&votes),
    }];
    engine.receive(ordinary(Some(&enter), None, &groups), None, sink)
}

fn assert_propose_checkpoint(e: &Engine<DurableStore<Disk>>) {
    let d = e.d();
    assert_eq!(
        (d.height, d.round, d.step),
        (BftHeight64(4), 2, Step::Propose)
    );
    assert_eq!(e.local_index(), Some(0));
    assert!(d.slot.is_none() && d.vc.is_none() && d.pending.is_none());
    assert!(d.intents[0].is_some() && d.intents[1..] == [None, None]);
    assert!(e.own_current(VoteKind::Enter).unwrap().verify(e.c()));
}

fn propose_checkpoint(elapsed: u64) -> Vec<u8> {
    let c = config([1, 2, 3, 1]);
    let store = DurableStore::open_buffered(Disk::default(), LIMITS).unwrap();
    let mut e = Engine::boot(store, keys()[0].clone(), c.clone()).unwrap();
    let mut out = Out::default();
    e.init(&c, BftHeight64(4), 0, &mut out).unwrap();
    jump(&mut e, 2, &mut out).unwrap();
    if elapsed > 0 {
        e.elapse(elapsed, &mut out).unwrap();
    }
    assert_propose_checkpoint(&e);
    e.checkpoint().unwrap();
    e.into_storage().into_backend().bytes.unwrap()
}

#[test]
fn reopened_propose_starts_choice_capture_with_a_proof() {
    let mode = std::env::var("CHOICE_REOPEN_MODE").ok();
    let path = || std::env::var_os("CHOICE_REOPEN_IMAGE").unwrap();
    let bytes = match mode.as_deref() {
        Some("prepare") => {
            assert!(!network_trace::choice::enabled());
            let bytes = propose_checkpoint(0);
            std::fs::write(path(), &bytes).unwrap();
            println!("CHOICE_REOPEN_IMAGE {}", blake3::hash(&bytes));
            return;
        }
        Some("on" | "off" | "open-failure") => std::fs::read(path()).unwrap(),
        None => propose_checkpoint(0),
        Some(other) => panic!("unknown checkpoint audit mode {other}"),
    };
    let image = blake3::hash(&bytes);
    let disk = Disk {
        bytes: Some(bytes),
        ..Disk::default()
    };
    let store = DurableStore::open_buffered(disk, LIMITS).unwrap();
    let mut out = Out::default();
    let mut e = Engine::recover(store, keys()[0].clone(), &mut out).unwrap();
    assert_propose_checkpoint(&e);
    assert!(
        out.sent
            .iter()
            .any(|(_, vote, _, _)| { vote.as_ref() == e.own_current(VoteKind::Enter) })
    );
    if let Some(mode) = &mode {
        assert_eq!(network_trace::choice::enabled(), mode == "on");
        println!(
            "CHOICE_REOPEN_RESTORED {image} {} {} {} {:?}",
            e.d().height,
            e.d().round,
            e.local_index().unwrap(),
            e.d().step
        );
    }

    let body = b"after reopen";
    let h = header(e.c(), 2, Some(0), body);
    let id = h.content.id;
    let votes = [1, 2].map(|i| vote(e.c(), i, 0, VoteKind::Prevote, Some(id)));
    let groups = [Group {
        kind: CertKind::Polka { round: 0, id },
        votes: Votes::Dense(&votes),
    }];
    let proposal = Proposal { header: &h, body };
    assert!(votes.iter().all(|vote| vote.verify(e.c())));
    e.receive(
        ordinary(None, Some(proposal), &groups),
        Some(Status::Valid),
        &mut out,
    )
    .unwrap();
    assert!(e.d().justified);
    let retained = e.proposal(e.d().slot.unwrap());
    assert_eq!((retained.header, retained.body), (&h, body.as_slice()));
    let own = e.own_current(VoteKind::Prevote).unwrap();
    assert_eq!(own.content.id, Some(id));
    assert!(own.verify(e.c()));
    assert_eq!(
        out.sent
            .iter()
            .filter(|(_, vote, _, _)| vote.as_ref() == Some(own))
            .count(),
        1
    );
    if mode.is_some() {
        let confirmed = votes
            .iter()
            .map(|v| vote_identity(v.content))
            .collect::<Vec<_>>()
            .join(",");
        println!(
            "CHOICE_REOPEN_PROOF {}:{}:{}:0:{} 1,2,3,1 {confirmed}",
            retained.header.content.height,
            retained.header.content.round,
            retained.header.content.signer,
            hex::encode(body_id(retained.body)),
        );
        println!("CHOICE_REOPEN_PREVOTE {}", vote_identity(own.content));
    }
}

fn round_checkpoint_state(store: &impl Storage) -> String {
    let descriptor = store.descriptor().expect("checkpoint has a round");
    let own = store
        .own(VoteKind::Enter)
        .expect("checkpoint has its original ENTER");
    let times = descriptor
        .timers
        .map(|timer| {
            if timer.active {
                format!("{}:{}:{}", timer.height, timer.round, timer.remaining)
            } else {
                "-".into()
            }
        })
        .join(",");
    let weights = store
        .config()
        .unwrap()
        .members()
        .iter()
        .map(|member| member.weight.to_string())
        .collect::<Vec<_>>()
        .join(",");
    assert_eq!(own.content.id, None);
    let mut own_votes = format!(
        "{}:{}:E:{}:-",
        own.content.height, own.content.round, own.content.signer
    );
    for kind in [VoteKind::Prevote, VoteKind::Precommit] {
        if let Some(vote) = store.own(kind) {
            own_votes.push(',');
            own_votes.push_str(&vote_identity(vote.content));
        }
    }
    format!(
        "{} {} {} {:?} {weights} {times} {own_votes}",
        descriptor.height, descriptor.round, own.content.signer, descriptor.step
    )
}

fn load_round_checkpoint(
    checkpoint: impl FnOnce() -> Vec<u8>,
    mode: Option<&str>,
) -> Option<(DurableStore<Disk>, blake3::Hash)> {
    let path = || std::env::var_os("ROUND_REOPEN_IMAGE").unwrap();
    let bytes = match mode {
        Some("prepare") => {
            assert!(!network_trace::rounds::enabled());
            let bytes = checkpoint();
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path())
                .unwrap()
                .write_all(&bytes)
                .unwrap();
            println!("ROUND_REOPEN_IMAGE {}", blake3::hash(&bytes));
            return None;
        }
        Some("on" | "off" | "open-failure") => std::fs::read(path()).unwrap(),
        None => checkpoint(),
        Some(other) => panic!("unknown round checkpoint audit mode {other}"),
    };
    if let Some(mode) = mode {
        assert_eq!(network_trace::rounds::enabled(), mode == "on");
    }
    let image = blake3::hash(&bytes);
    let disk = Disk {
        bytes: Some(bytes),
        ..Disk::default()
    };
    Some((DurableStore::open_buffered(disk, LIMITS).unwrap(), image))
}

fn check_reopened_round_timer(
    checkpoint: impl FnOnce() -> Vec<u8>,
    countdowns: [Option<u64>; 4],
    assert_state: impl Fn(&Engine<DurableStore<Disk>>),
) {
    let mode = std::env::var("ROUND_REOPEN_MODE").ok();
    let Some((store, image)) = load_round_checkpoint(checkpoint, mode.as_deref()) else {
        return;
    };
    let opened = round_checkpoint_state(&store);
    let saved = store.descriptor().unwrap();
    let mut timers = countdowns.map(|remaining| Timer {
        active: remaining.is_some(),
        remaining: remaining.unwrap_or(0),
        height: saved.height,
        round: saved.round,
    });
    assert_eq!(saved.timers, timers);
    let kinds = [VoteKind::Enter, VoteKind::Prevote, VoteKind::Precommit];
    let own = kinds.map(|kind| store.own(kind).cloned());
    let assert_votes = |e: &Engine<DurableStore<Disk>>, out: &Out| {
        assert_eq!(
            kinds.map(|kind| e.own_current(kind)),
            own.each_ref().map(Option::as_ref)
        );
        assert!(
            out.sent
                .iter()
                .map(|(_, vote, _, _)| vote.as_ref())
                .eq(own.iter().filter_map(Option::as_ref).map(Some))
        );
        // Recovery retains locally signed votes but drops the volatile peer rows.
        assert_eq!(e.pv[0].as_ref(), own[VoteKind::Prevote.index()].as_ref());
        assert!(e.pv[1..].iter().chain(&e.pc).all(Option::is_none));
        assert!(out.decisions.is_empty());
    };

    let mut out = Out::default();
    let mut e = Engine::recover(store, keys()[0].clone(), &mut out).unwrap();
    assert_state(&e);
    assert_votes(&e, &out);
    let restored = round_checkpoint_state(&e.store);
    assert_eq!(restored, opened);

    e.elapse(1, &mut out).unwrap();
    for timer in timers.iter_mut().filter(|timer| timer.active) {
        timer.remaining = timer.remaining.saturating_sub(1);
    }
    assert_eq!(e.d().timers, timers);
    assert_state(&e);
    assert_votes(&e, &out);
    let ticked = round_checkpoint_state(&e.store);
    e.checkpoint().unwrap();
    let persisted = DurableStore::open_buffered(e.into_storage().into_backend(), LIMITS).unwrap();
    assert_eq!(round_checkpoint_state(&persisted), ticked);
    assert_eq!(kinds.map(|kind| persisted.own(kind).cloned()), own);
    if mode.is_some() {
        println!("ROUND_REOPEN opened {image} {opened}");
        println!("ROUND_REOPEN restored {restored}");
        println!("ROUND_REOPEN ticked {ticked}");
    }
}

#[test]
fn reopened_propose_starts_round_capture_from_saved_timer() {
    check_reopened_round_timer(
        || propose_checkpoint(1),
        [Some(35), None, None, None],
        assert_propose_checkpoint,
    );
}

fn prevote_checkpoint() -> Vec<u8> {
    let c = config([1, 2, 3, 1]);
    let store = DurableStore::open_buffered(Disk::default(), LIMITS).unwrap();
    let mut e = Engine::boot(store, keys()[0].clone(), c.clone()).unwrap();
    let mut out = Out::default();
    e.init(&c, BftHeight64(4), 0, &mut out).unwrap();
    e.elapse(c.timeouts.propose, &mut out).unwrap();
    assert_eq!(e.d().step, Step::Prevote);
    assert!(!e.d().timers[2].active);
    // The peers supply a prevote quorum without a proposal or a nil quorum.
    let id = body_id(b"unavailable proposal");
    for seat in [1, 2] {
        let peer = vote(&c, seat, 0, VoteKind::Prevote, Some(id));
        e.receive(ordinary(Some(&peer), None, &[]), None, &mut out)
            .unwrap();
        assert_eq!(e.pv[seat].as_ref(), Some(&peer));
    }
    assert!(e.d().timers[2].active);
    assert_eq!(e.d().timers[2].remaining, c.timeouts.prevote);
    e.elapse(1, &mut out).unwrap();
    e.checkpoint().unwrap();
    e.into_storage().into_backend().bytes.unwrap()
}

#[test]
fn reopened_prevote_starts_round_capture_from_saved_timer() {
    check_reopened_round_timer(prevote_checkpoint, [Some(0), None, Some(4), None], |e| {
        let d = e.d();
        assert_eq!(
            (d.height, d.round, d.step),
            (BftHeight64(4), 0, Step::Prevote)
        );
        assert_eq!(e.local_index(), Some(0));
        assert!(d.slot.is_none() && d.vc.is_none() && d.pending.is_none());
        assert!(d.intents[..2].iter().all(Option::is_some) && d.intents[2].is_none());
        assert!(e.own_current(VoteKind::Enter).unwrap().verify(e.c()));
        let own = e.own_current(VoteKind::Prevote).unwrap();
        assert!(own.content.id.is_none() && own.verify(e.c()));
    });
}

#[test]
fn reopened_prevote_expires_at_saved_deadline() {
    let mode = std::env::var("ROUND_REOPEN_MODE").ok();
    let Some((store, image)) = load_round_checkpoint(prevote_checkpoint, mode.as_deref()) else {
        return;
    };
    let opened = round_checkpoint_state(&store);
    let enter = store.own(VoteKind::Enter).unwrap().clone();
    let prevote = store.own(VoteKind::Prevote).unwrap().clone();
    assert!(store.own(VoteKind::Precommit).is_none());

    let mut out = Out::default();
    let mut e = Engine::recover(store, keys()[0].clone(), &mut out).unwrap();
    let assert_waiting = |e: &Engine<DurableStore<Disk>>, out: &Out, remaining| {
        let d = e.d();
        assert_eq!(
            (d.height, d.round, d.step),
            (BftHeight64(4), 0, Step::Prevote)
        );
        assert_eq!(
            d.timers[2],
            Timer {
                active: true,
                height: BftHeight64(4),
                round: 0,
                remaining
            }
        );
        assert!(d.intents[2].is_none());
        assert!(e.own_current(VoteKind::Precommit).is_none());
        assert_eq!(
            out.sent,
            [
                (Target::All, Some(enter.clone()), None, Message::Ordinary),
                (Target::All, Some(prevote.clone()), None, Message::Ordinary),
            ]
        );
    };
    assert_waiting(&e, &out, 4);
    let restored = round_checkpoint_state(&e.store);
    assert_eq!(restored, opened);
    let mut refinement = super::refinement_prevote_expiry::Refinement::recover(&e, &out);

    e.elapse(3, &mut out).unwrap();
    assert_waiting(&e, &out, 1);
    refinement.elapse(&e, &out, 3);
    let before_expiry = round_checkpoint_state(&e.store);

    e.elapse(1, &mut out).unwrap();
    refinement.elapse(&e, &out, 1);
    assert_eq!(
        (e.d().height, e.d().round, e.d().step),
        (BftHeight64(4), 0, Step::Precommit)
    );
    let vote = e.own_current(VoteKind::Precommit).unwrap().clone();
    assert!(vote.verify(e.c()));
    assert_eq!(
        vote.content,
        VoteContent {
            height: BftHeight64(4),
            round: 0,
            kind: VoteKind::Precommit,
            id: None,
            signer: 0
        }
    );
    assert_eq!(e.d().timers[2].remaining, 0);
    assert_eq!(e.d().intents[2], Some(vote.content));
    assert_eq!(e.own_current(VoteKind::Enter), Some(&enter));
    assert_eq!(e.own_current(VoteKind::Prevote), Some(&prevote));
    assert_eq!(e.pv[0].as_ref(), Some(&prevote));
    assert_eq!(e.pc[0].as_ref(), Some(&vote));
    assert!(e.pv[1..].iter().chain(&e.pc[1..]).all(Option::is_none));
    assert_eq!(
        out.sent,
        [
            (Target::All, Some(enter), None, Message::Ordinary),
            (Target::All, Some(prevote), None, Message::Ordinary),
            (Target::All, Some(vote.clone()), None, Message::Ordinary),
        ]
    );
    assert_eq!((out.decisions.len(), out.acquire, out.retries), (0, 0, 0));
    let expired = round_checkpoint_state(&e.store);
    // Publication must already have installed the signed precommit.
    let persisted = DurableStore::open_buffered(e.into_storage().into_backend(), LIMITS).unwrap();
    assert_eq!(round_checkpoint_state(&persisted), expired);
    assert_eq!(persisted.own(VoteKind::Precommit), Some(&vote));
    if mode.is_some() {
        println!("ROUND_REOPEN opened {image} {opened}");
        println!("ROUND_REOPEN restored {restored}");
        println!("ROUND_REOPEN before_expiry {before_expiry}");
        println!("ROUND_REOPEN expired {expired}");
        println!("ROUND_REOPEN signed {}", signature_identity(&vote));
    }
}

fn deliver_prevotes(
    height: u64,
    round: u64,
    engine: &mut Engine<DurableStore<Disk>>,
    sink: &mut Interrupt,
) {
    for signer in [1, 2] {
        let peer = Vote::sign(
            engine.c(),
            &keys()[signer],
            VoteContent {
                height: BftHeight64(height),
                round,
                kind: VoteKind::Prevote,
                id: None,
                signer: signer as u32,
            },
        );
        engine
            .receive(ordinary(Some(&peer), None, &[]), None, sink)
            .unwrap();
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Advance {
    Retained,
    Applied,
    Success,
}

fn retirement(height: u64, round: u64, outcome: Advance, mode: Emission) {
    witness(|| format!("Advance {height} {round} {outcome:?} {mode:?}"));
    let c = config([1; 4]);
    let disk = Disk {
        fail_write: (outcome != Advance::Success).then_some(FailAt::Position(height, round)),
        apply_on_error: outcome == Advance::Applied,
        ..Disk::default()
    };
    let mut sink = Interrupt {
        phase: VoteKind::Prevote,
        cut: Cut::AfterPublish,
        failed: disk.failed.clone(),
        calls: Cell::new(0),
        sent: Vec::new(),
    };
    let store = DurableStore::open_buffered(disk, LIMITS).unwrap();
    let mut engine = Engine::boot(store, keys()[0].clone(), c.clone()).unwrap();
    engine.set_emission(mode);
    engine.init(&c, BftHeight64(4), 0, &mut sink).unwrap();
    jump(&mut engine, 1, &mut sink).unwrap();
    engine
        .elapse(c.timeouts.at(0, 1).unwrap(), &mut sink)
        .unwrap();
    assert_eq!(sink.calls.get(), 1);
    let result = if height == 4 {
        jump(&mut engine, round, &mut sink)
    } else {
        engine
            .init(&c, BftHeight64(height), 0, &mut sink)
            .map(|started| assert!(started))
    };
    if outcome == Advance::Success {
        result.unwrap();
    } else {
        assert_eq!(result, Err(Error::Storage));
        assert!(!engine.is_active());
        assert_eq!(engine.checkpoint(), Err(Error::Inactive));
        witness(|| "Stopped".into());
    }
    witness(|| "Crash".into());
    let disk = Disk {
        bytes: engine.into_storage().into_backend().bytes,
        ..Disk::default()
    };
    sink.failed = disk.failed.clone();
    let store = DurableStore::open_buffered(disk, LIMITS).unwrap();
    let mut recovered =
        Engine::recover_with_emission(store, keys()[0].clone(), mode, &mut sink).unwrap();
    let expected = if outcome == Advance::Retained {
        (4, 1)
    } else {
        (height, round)
    };
    assert_eq!((recovered.d().height.0, recovered.d().round), expected);
    // Retry the old INIT and deliver the missing round 1 prevotes. Only a
    // retained checkpoint may complete the old nil quorum with a new signature.
    assert!(!recovered.init(&c, BftHeight64(4), 0, &mut sink).unwrap());
    deliver_prevotes(4, 1, &mut recovered, &mut sink);
    if expected != (4, 1) {
        assert!(recovered.own_current(VoteKind::Precommit).is_none());
        recovered
            .elapse(c.timeouts.at(0, round).unwrap(), &mut sink)
            .unwrap();
        deliver_prevotes(height, round, &mut recovered, &mut sink);
    }
    let v = recovered.own_current(VoteKind::Precommit).unwrap();
    assert_eq!((v.content.height.0, v.content.round), expected);
    assert!(v.verify(&c));
    witness(|| "End".into());
}

/// A round jump durably authorizes ENTER before signing it. A reported failure
/// of the signed-image replacement can leave either that intent or the signature.
#[test]
fn round_entry_recovers_both_signed_checkpoint_failure_outcomes() {
    struct EntryDisk {
        disk: Disk,
        installed: Rc<RefCell<Option<Vec<u8>>>>,
    }
    impl AtomicBlockStore for EntryDisk {
        fn block_size(&self) -> usize {
            self.disk.block_size()
        }
        fn load(&mut self, target: &mut [u8]) -> Result<bool> {
            self.disk.load(target)
        }
        fn replace(&mut self, next: &[u8]) -> Result<()> {
            let result = self.disk.replace(next);
            // Observe the bytes actually retained by the backend, including both
            // outcomes of a replacement that reports an error.
            *self.installed.borrow_mut() = self.disk.bytes.clone();
            result
        }
    }
    struct EntrySink {
        failed: Rc<Cell<bool>>,
        installed: Rc<RefCell<Option<Vec<u8>>>>,
        expected_intent: Cell<VoteContent>,
        expected_config: Id,
        calls: Cell<usize>,
        sent: Vec<Vote>,
        proofs: Vec<Vec<(CertKind, Vec<Vote>)>>,
    }
    impl Sink for EntrySink {
        fn with_signing_permit<T>(
            &self,
            kind: Option<VoteKind>,
            sign: impl FnOnce() -> Result<T>,
        ) -> Result<T> {
            assert!(!self.failed.get(), "signing after a checkpoint failure");
            assert_eq!(kind, Some(VoteKind::Enter));
            let installed = Disk {
                bytes: self.installed.borrow().clone(),
                ..Disk::default()
            };
            let durable = DurableStore::open_buffered(installed, LIMITS).unwrap();
            let descriptor = durable.descriptor().expect("intent installed before signing");
            let expected = self.expected_intent.get();
            assert_eq!(descriptor.config, self.expected_config);
            assert_eq!((descriptor.height, descriptor.round), (expected.height, expected.round));
            assert_eq!(descriptor.intents[VoteKind::Enter.index()], Some(expected));
            let signed = sign()?;
            self.calls.set(self.calls.get() + 1);
            Ok(signed)
        }
        fn send(&mut self, target: Target, frame: Frame<'_>) {
            assert!(!self.failed.get(), "publication after a checkpoint failure");
            assert_eq!(target, Target::All);
            assert_eq!(frame.message, Message::Ordinary);
            assert!(frame.proposal.is_none());
            self.sent.push(frame.outer.expect("ENTER output").clone());
            self.proofs.push(
                frame
                    .groups
                    .iter()
                    .map(|group| (group.kind, group.votes.iter().cloned().collect()))
                    .collect(),
            );
        }
        fn decided(&mut self, _: BftHeight64, _: Proposal<'_>, _: Group<'_>) {
            panic!("unexpected decision");
        }
    }

    for mode in [Emission::Reference, Emission::CompactLive, Emission::Guided] {
        for applied in [false, true] {
            let c = config([1; 4]);
            let disk = Disk {
                fail_write: Some(FailAt::SignedAt(VoteKind::Enter, 4, 1)),
                apply_on_error: applied,
                ..Disk::default()
            };
            let installed = Rc::new(RefCell::new(disk.bytes.clone()));
            let mut sink = EntrySink {
                failed: disk.failed.clone(),
                installed: installed.clone(),
                expected_intent: Cell::new(VoteContent {
                    height: BftHeight64(4),
                    round: 0,
                    kind: VoteKind::Enter,
                    id: None,
                    signer: 0,
                }),
                expected_config: c.hash(),
                calls: Cell::new(0),
                sent: Vec::new(),
                proofs: Vec::new(),
            };
            let store = DurableStore::open_buffered(EntryDisk { disk, installed }, LIMITS).unwrap();
            let mut engine = Engine::boot(store, keys()[0].clone(), c.clone()).unwrap();
            engine.set_emission(mode);
            engine.init(&c, BftHeight64(4), 0, &mut sink).unwrap();
            let retired = engine.own_current(VoteKind::Enter).unwrap().clone();
            sink.calls.set(0);
            sink.sent.clear();
            sink.proofs.clear();

            sink.expected_intent.set(VoteContent { round: 1, ..sink.expected_intent.get() });
            assert_eq!(jump(&mut engine, 1, &mut sink), Err(Error::Storage));
            assert!(sink.failed.get());
            assert!(!engine.is_active());
            assert_eq!(sink.calls.get(), 1);
            assert!(sink.sent.is_empty());
            assert_eq!(engine.elapse(1, &mut sink), Err(Error::Inactive));
            assert_eq!(engine.checkpoint(), Err(Error::Inactive));
            assert_eq!(sink.calls.get(), 1);
            assert!(sink.sent.is_empty());

            let bytes = engine.into_storage().into_backend().disk.bytes.unwrap();
            let reopened = Disk {
                bytes: Some(bytes),
                ..Disk::default()
            };
            sink.failed = reopened.failed.clone();
            sink.calls.set(0);
            let store = DurableStore::open_buffered(EntryDisk {
                disk: reopened,
                installed: sink.installed.clone(),
            }, LIMITS).unwrap();
            let descriptor = store.descriptor().unwrap();
            assert_eq!((descriptor.height, descriptor.round), (BftHeight64(4), 1));
            let intent = descriptor.intents[VoteKind::Enter.index()].unwrap();
            assert_eq!(
                intent,
                VoteContent {
                    height: BftHeight64(4),
                    round: 1,
                    kind: VoteKind::Enter,
                    id: None,
                    signer: 0,
                }
            );
            let stored = store
                .own(VoteKind::Enter)
                .filter(|vote| vote.content == intent)
                .cloned();
            assert_eq!(stored.is_some(), applied);
            if !applied {
                assert_eq!(store.own(VoteKind::Enter), Some(&retired));
            }
            if let Some(vote) = &stored {
                assert_eq!(vote.content, intent);
                assert!(vote.verify(&c));
            }
            let mut recovered =
                Engine::recover_with_emission(store, keys()[0].clone(), mode, &mut sink).unwrap();
            let enter = recovered.own_current(VoteKind::Enter).unwrap().clone();
            assert_eq!(enter.content, intent);
            assert!(enter.verify(&c));
            assert_ne!(enter.content, retired.content);
            if let Some(stored) = stored {
                assert_eq!(enter, stored);
            }
            assert_eq!(sink.calls.get(), usize::from(!applied));
            assert_eq!(sink.sent, [enter.clone()]);
            // Guided replay is bare. Reference and CompactLive recovery retain
            // the witness that justified entering the round.
            let expected_proof = if mode == Emission::Guided {
                Vec::new()
            } else {
                vec![(
                    CertKind::Jump { round: 1 },
                    vec![
                        vote(&c, 1, 1, VoteKind::Enter, None),
                        vote(&c, 2, 1, VoteKind::Prevote, None),
                    ],
                )]
            };
            assert_eq!(sink.proofs, [expected_proof.clone()]);
            // A stale height initialization and periodic replay must retain
            // the recovered signature without reopening the retired round.
            assert!(!recovered.init(&c, BftHeight64(4), 0, &mut sink).unwrap());
            recovered.elapse(c.rho, &mut sink).unwrap();
            assert_eq!(sink.calls.get(), usize::from(!applied));
            assert!(sink.sent.len() > 1);
            assert!(sink.sent.iter().all(|vote| vote == &enter));
            assert!(sink.proofs.iter().all(|proof| proof == &expected_proof));
            let persisted =
                DurableStore::open_buffered(recovered.into_storage().into_backend(), LIMITS)
                    .unwrap();
            assert_eq!(persisted.own(VoteKind::Enter), Some(&enter));
            assert_eq!(persisted.descriptor().unwrap().intents[0], Some(intent));
            println!(
                "ENTER_RECOVERY {mode:?} applied={applied} signer_calls={} vote={}:{}",
                sink.calls.get(),
                enter.content.round,
                hex::encode(enter.signature.as_bytes())
            );
        }
    }
}

#[test]
fn signing_recovery_boundaries() {
    let witness_file = std::env::var_os("SIGNING_WITNESS_TRACE").map(|path| {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .expect("open a fresh signing witness manifest");
        MANIFEST.with_borrow_mut(|capture| *capture = Some("SigningWitness 1\n".into()));
        file
    });
    let modes = [Emission::Reference, Emission::CompactLive, Emission::Guided];
    for phase in [VoteKind::Prevote, VoteKind::Precommit] {
        for nil in [false, true] {
            for cut in [
                Cut::BeforeWrite,
                Cut::IntentApplied,
                Cut::BeforeSign,
                Cut::AfterSign,
                Cut::BeforePublish,
                Cut::VoteApplied,
                Cut::AfterPublish,
            ] {
                for mode in modes {
                    run(phase, nil, cut, mode, [1; 4]);
                }
            }
        }
    }
    for (height, round) in [(4, 2), (5, 0)] {
        for outcome in [Advance::Retained, Advance::Applied, Advance::Success] {
            for mode in modes {
                retirement(height, round, outcome, mode);
            }
        }
    }
    for mode in modes {
        run(VoteKind::Prevote, true, Cut::BeforeSign, mode, [7, 1, 1, 1]);
    }
    if let Some(mut file) = witness_file {
        let manifest = MANIFEST.with_borrow_mut(|capture| capture.take().unwrap());
        file.write_all(manifest.as_bytes())
            .expect("write signing witness manifest");
    }
}

fn precommit_checkpoint() -> Vec<u8> {
    let c = config([1, 2, 3, 1]);
    let store = DurableStore::open_buffered(Disk::default(), LIMITS).unwrap();
    let mut e = Engine::boot(store, keys()[0].clone(), c.clone()).unwrap();
    let mut out = Out::default();
    e.init(&c, BftHeight64(4), 0, &mut out).unwrap();
    e.elapse(c.timeouts.propose, &mut out).unwrap();
    for kind in [VoteKind::Prevote, VoteKind::Precommit] {
        for seat in [1, 2] {
            let peer = vote(&c, seat, 0, kind, None);
            e.receive(ordinary(Some(&peer), None, &[]), None, &mut out)
                .unwrap();
        }
    }
    assert_eq!(e.d().step, Step::Precommit);
    assert_eq!(e.d().timers[3].remaining, c.timeouts.precommit);
    e.elapse(1, &mut out).unwrap();
    e.checkpoint().unwrap();
    e.into_storage().into_backend().bytes.unwrap()
}

#[test]
fn reopened_precommit_expires_then_waits_for_current_quorum() {
    let mode = std::env::var("ROUND_REOPEN_MODE").ok();
    let Some((store, image)) = load_round_checkpoint(precommit_checkpoint, mode.as_deref()) else {
        return;
    };
    let opened = round_checkpoint_state(&store);
    let own = [VoteKind::Enter, VoteKind::Prevote, VoteKind::Precommit]
        .map(|kind| store.own(kind).unwrap().clone());
    let mut out = Out::default();
    let mut e = Engine::recover(store, keys()[0].clone(), &mut out).unwrap();
    let c = e.c().clone();
    let assert_waiting = |e: &Engine<DurableStore<Disk>>, out: &Out, remaining| {
        assert_eq!(
            (e.d().height, e.d().round, e.d().step),
            (BftHeight64(4), 0, Step::Precommit)
        );
        assert_eq!(
            e.d().timers[3],
            Timer {
                active: true,
                height: BftHeight64(4),
                round: 0,
                remaining
            }
        );
        let repeats = if remaining == 0 { 2 } else { 1 };
        assert_eq!(
            out.sent,
            (0..repeats)
                .flat_map(|_| own.iter().cloned())
                .map(|vote| (Target::All, Some(vote), None, Message::Ordinary))
                .collect::<Vec<_>>()
        );
        assert!(out.decisions.is_empty());
        assert_eq!(e.own_current(VoteKind::Precommit), Some(&own[2]));
    };
    assert_waiting(&e, &out, 9);
    assert!(e.pv[1..].iter().chain(&e.pc[1..]).all(Option::is_none));
    let restored = round_checkpoint_state(&e.store);
    assert_eq!(opened, restored);
    e.elapse(8, &mut out).unwrap();
    assert_waiting(&e, &out, 1);
    let before_expiry = round_checkpoint_state(&e.store);
    e.elapse(1, &mut out).unwrap();
    assert_waiting(&e, &out, 0);
    let expired = round_checkpoint_state(&e.store);
    let peers = [1, 2].map(|seat| vote(&c, seat, 0, VoteKind::Precommit, None));
    e.receive(ordinary(Some(&peers[0]), None, &[]), None, &mut out)
        .unwrap();
    assert_waiting(&e, &out, 0);
    let insufficient = round_checkpoint_state(&e.store);
    let sent_before_entry = out.sent.len();
    e.receive(ordinary(Some(&peers[1]), None, &[]), None, &mut out)
        .unwrap();
    assert_eq!(
        (e.d().height, e.d().round, e.d().step),
        (BftHeight64(4), 1, Step::Propose)
    );
    let group = e.group(e.d().entry.expect("the round carries timeout evidence"));
    assert_eq!(group.kind, CertKind::Timeout { round: 0 });
    let proof = group.votes.iter().cloned().collect::<Vec<_>>();
    assert_eq!(proof, [own[2].clone(), peers[0].clone(), peers[1].clone()]);
    assert!(proof.iter().all(|vote| vote.verify(&c)));
    let enter = e.own_current(VoteKind::Enter).unwrap().clone();
    assert_eq!(
        enter.content,
        VoteContent {
            height: BftHeight64(4),
            round: 1,
            kind: VoteKind::Enter,
            id: None,
            signer: 0
        }
    );
    assert!(enter.verify(&c));
    assert_eq!(
        &out.sent[sent_before_entry..],
        &[(Target::All, Some(enter.clone()), None, Message::Ordinary)]
    );
    let advanced = round_checkpoint_state(&e.store);
    for peer in &peers {
        e.receive(ordinary(Some(peer), None, &[]), None, &mut out)
            .unwrap();
    }
    assert_eq!(e.d().round, 1);
    assert_eq!(out.sent.len(), sent_before_entry + 1);
    let persisted = DurableStore::open_buffered(e.into_storage().into_backend(), LIMITS).unwrap();
    assert_eq!(round_checkpoint_state(&persisted), advanced);
    assert_eq!(persisted.own(VoteKind::Enter), Some(&enter));
    if mode.is_some() {
        println!("ROUND_REOPEN opened {image} {opened}");
        println!("ROUND_REOPEN restored {restored}");
        println!("ROUND_REOPEN before_expiry {before_expiry}");
        println!("ROUND_REOPEN expired {expired}");
        println!("ROUND_REOPEN insufficient {insufficient}");
        println!("ROUND_REOPEN advanced {advanced}");
        let proof = proof
            .iter()
            .map(|vote| vote_identity(vote.content))
            .collect::<Vec<_>>()
            .join(",");
        println!("ROUND_REOPEN timeout Timeout:0/{proof}");
        println!(
            "ROUND_REOPEN enter 4:1:E:0:-:{}",
            hex::encode(blake3::hash(enter.signature.as_bytes()).as_bytes())
        );
    }
}
