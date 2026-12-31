//! Default runtime clocks with the network and validator scheduled by the test.

use super::*;

fn guided() -> (Config, Engine<MemoryStore>, Out) {
    let c = Config::new(
        domain(),
        config([1; 4]).members,
        1024,
        500,
        runtime::DEFAULT_TIMEOUTS,
    )
    .unwrap();
    let mut e = Engine::boot(MemoryStore::default(), keys()[1].clone(), c.clone()).unwrap();
    let mut out = Out::default();
    e.set_emission(Emission::Guided);
    e.init(&c, BftHeight64(4), 0, &mut out).unwrap();
    (c, e, out)
}

fn bring_prevote_timer(c: &Config, e: &mut Engine<MemoryStore>, out: &mut Out, id: Id) {
    for i in [0, 2, 3] {
        let v = vote(c, i, 0, VoteKind::Prevote, Some(id));
        e.receive(ordinary(Some(&v), None, &[]), None, out).unwrap();
    }
    assert!(e.d().timers[1].active);
}

fn audit_deadline(
    e: &Engine<MemoryStore>,
    index: usize,
    limit: u64,
    before: Timer,
    almost: Timer,
    own: &Vote,
) {
    let Ok(mode) = std::env::var("ROUND_AUDIT") else {
        return;
    };
    assert_eq!(network_trace::rounds::enabled(), mode == "on");
    let render = |timer: Timer| {
        assert!(timer.active);
        format!("{}:{}:{}", timer.height, timer.round, timer.remaining)
    };
    let asking = e.d().slot.is_some_and(|slot| e.asking[slot.index]);
    let c = own.content;
    assert_eq!(c.kind, VoteKind::Prevote);
    assert_eq!(c.id, None);
    println!(
        "ROUND_AUDIT {index} {limit} {} {} {} {asking} {}:{}:V:{}:-",
        render(before),
        render(almost),
        render(e.d().timers[index]),
        c.height,
        c.round,
        c.signer
    );
}

#[test]
fn default_timer_with_unanswered_install() {
    for early in [false, true] {
        let (c, mut e, mut out) = guided();
        let h = header(&c, 0, None, b"late");
        let limit = if early {
            bring_prevote_timer(&c, &mut e, &mut out, h.content.id);
            c.timeouts.prevote
        } else {
            c.timeouts.propose
        };
        let index = usize::from(early);
        let before = e.d().timers[index];
        e.elapse_coalesced(limit - 1, &mut out).unwrap();
        let almost = e.d().timers[index];
        let p = Proposal {
            header: &h,
            body: b"late",
        };
        e.receive(ordinary(None, Some(p), &[]), None, &mut out)
            .unwrap();
        let tag = e.body_tag(e.d().slot.unwrap());
        assert!(e.own_current(VoteKind::Prevote).is_none());
        e.elapse_coalesced(1, &mut out).unwrap();
        assert_eq!(e.d().timers[usize::from(early)].remaining, 0);
        assert_eq!(e.own_current(VoteKind::Prevote).unwrap().content.id, None);
        audit_deadline(
            &e,
            index,
            limit,
            before,
            almost,
            e.own_current(VoteKind::Prevote).unwrap(),
        );
        e.elapse_coalesced(1, &mut out).unwrap();
        e.validity(tag, Status::Valid, &mut out).unwrap();
        assert_eq!(e.own_current(VoteKind::Prevote).unwrap().content.id, None);
    }
}

#[test]
fn default_timer_without_a_proposal() {
    for early in [false, true] {
        let (c, mut e, mut out) = guided();
        let limit = if early {
            bring_prevote_timer(&c, &mut e, &mut out, body_id(b"late"));
            c.timeouts.prevote
        } else {
            c.timeouts.propose
        };
        let index = usize::from(early);
        let before = e.d().timers[index];
        e.elapse_coalesced(limit - 1, &mut out).unwrap();
        let almost = e.d().timers[index];
        assert!(e.own_current(VoteKind::Prevote).is_none());
        e.elapse_coalesced(1, &mut out).unwrap();
        assert_eq!(e.own_current(VoteKind::Prevote).unwrap().content.id, None);
        audit_deadline(
            &e,
            index,
            limit,
            before,
            almost,
            e.own_current(VoteKind::Prevote).unwrap(),
        );
    }
}

#[test]
fn equal_two_thirds_does_not_arm_either_timer() {
    let c = config([1, 1, 2, 2]);
    let (mut e, mut out) = engine(&c, 3, 4, 0);
    // Independent reads for this finite threshold schedule: no production trace formatter.
    // This checks local table/timer fidelity, not packet delivery or other rosters.
    let audit = |label: &str, e: &Engine<MemoryStore>| {
        let Ok(mode) = std::env::var("ROUND_AUDIT") else {
            return;
        };
        assert_eq!(network_trace::rounds::enabled(), mode == "on");
        let d = e.d();
        let timers = d
            .timers
            .iter()
            .map(|t| {
                if t.active {
                    format!("{}:{}:{}", t.height, t.round, t.remaining)
                } else {
                    "-".to_string()
                }
            })
            .collect::<Vec<_>>()
            .join(",");
        let render = |v: &Vote| {
            let v = v.content;
            assert_eq!(v.id, None);
            let kind = match v.kind {
                VoteKind::Enter => "E",
                VoteKind::Prevote => "V",
                VoteKind::Precommit => "C",
            };
            format!("{}:{}:{kind}:{}:-", v.height, v.round, v.signer)
        };
        let votes = e
            .prevotes()
            .iter()
            .chain(e.precommits())
            .flatten()
            .map(render)
            .collect::<Vec<_>>()
            .join(",");
        let own = [VoteKind::Enter, VoteKind::Prevote, VoteKind::Precommit]
            .into_iter()
            .filter_map(|k| e.own_current(k))
            .map(render)
            .collect::<Vec<_>>()
            .join(",");
        println!(
            "ROUND_THRESHOLD_AUDIT {label} {} {} {:?} {timers} {} {own}",
            d.height,
            d.round,
            d.step,
            if votes.is_empty() { "-" } else { &votes }
        );
    };
    audit("initial", &e);
    for k in [VoteKind::Prevote, VoteKind::Precommit] {
        for i in 0..3 {
            let v = vote(&c, i, 0, k, None);
            e.receive(ordinary(Some(&v), None, &[]), None, &mut out)
                .unwrap();
            audit(&format!("{k:?}{i}"), &e);
        }
    }
    for elapsed in [10, 20] {
        e.elapse(10, &mut out).unwrap();
        audit(&format!("elapsed{elapsed}"), &e);
    }
    assert_eq!(e.d().step, Step::Propose);
    assert!(!e.d().timers[1].active && !e.d().timers[3].active);
}

#[test]
fn precommit_quorum_in_propose_advances_once() {
    let (c, mut e, mut out) = guided();
    let was_active = e.d().timers[3].active;
    for i in [0, 2, 3] {
        let v = vote(&c, i, 0, VoteKind::Precommit, None);
        e.receive(ordinary(Some(&v), None, &[]), None, &mut out)
            .unwrap();
    }
    let armed = e.d().timers[3];
    e.elapse_coalesced(c.timeouts.precommit - 1, &mut out)
        .unwrap();
    assert_eq!(e.d().timers[3].remaining, 1);
    let v = vote(&c, 0, 0, VoteKind::Precommit, None);
    let before_repeat = e.d().timers[3];
    e.receive(ordinary(Some(&v), None, &[]), None, &mut out)
        .unwrap();
    assert_eq!(e.d().timers[3].remaining, 1);
    let after_repeat = e.d().timers[3];
    e.elapse_coalesced(1, &mut out).unwrap();
    assert_eq!((e.d().round, e.d().step), (1, Step::Propose));
    assert!(e.own_current(VoteKind::Prevote).is_none());
    if let Ok(mode) = std::env::var("ROUND_AUDIT") {
        assert_eq!(network_trace::rounds::enabled(), mode == "on");
        let cert = e.group(e.d().entry.expect("retained timeout certificate"));
        let CertKind::Timeout { round } = cert.kind else {
            panic!("round entry did not keep its timeout certificate");
        };
        let votes = cert
            .votes
            .iter()
            .map(|v| {
                let c = v.content;
                assert_eq!(c.kind, VoteKind::Precommit);
                assert_eq!(c.id, None);
                format!("{}:{}:C:{}:-", c.height, c.round, c.signer)
            })
            .collect::<Vec<_>>()
            .join(",");
        assert!(armed.active && before_repeat.active && after_repeat.active);
        println!(
            "ROUND_ADVANCE_AUDIT {was_active} {} {} {} {} {} Timeout:{round}/{votes}",
            armed.remaining,
            before_repeat.remaining,
            after_repeat.remaining,
            e.d().height,
            e.d().round,
        );
    }
}
