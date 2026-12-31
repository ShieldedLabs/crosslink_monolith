//! Independent snapshots for the fixed tally audit fixtures.
use super::*;

fn vote_rows<'a>(votes: impl IntoIterator<Item = &'a Vote>) -> String {
    let parts: Vec<_> = votes
        .into_iter()
        .map(|vote| {
            let c = vote.content;
            let kind = match c.kind {
                VoteKind::Enter => 'E',
                VoteKind::Prevote => 'V',
                VoteKind::Precommit => 'C',
            };
            let value = c.id.map(hex::encode).unwrap_or_else(|| "-".into());
            format!("{}:{}:{kind}:{}:{value}", c.height, c.round, c.signer)
        })
        .collect();
    if parts.is_empty() {
        "-".into()
    } else {
        parts.join(",")
    }
}

fn table(e: &Engine<MemoryStore>) -> impl Iterator<Item = &Vote> {
    e.pv.iter().chain(&e.pc).flatten()
}

pub(super) fn receive(
    e: &mut Engine<MemoryStore>,
    frame: Frame<'_>,
    expected_admitted: &[&Vote],
    out: &mut Out,
) {
    let Ok(mode) = std::env::var("TALLY_AUDIT") else {
        e.receive(frame, None, out).unwrap();
        return;
    };
    assert_eq!(network_trace::tally::enabled(), mode == "on");
    let height = e.d().height;
    let round = e.d().round;
    let started = e.d().step != Step::PreRound;
    let local = e.local_index().unwrap();
    let weights: Vec<_> = e.c().members().iter().map(|member| member.weight).collect();
    let powers = weights
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let own = vote_rows(
        [VoteKind::Prevote, VoteKind::Precommit]
            .into_iter()
            .filter_map(|kind| e.store.own(kind))
            .filter(|vote| (vote.content.height, vote.content.round) == (height, round)),
    );
    let before = vote_rows(table(e));
    let admitted = vote_rows(expected_admitted.iter().copied());
    let positions = usize::from(frame.outer.is_some())
        + frame
            .groups
            .iter()
            .map(|g| g.votes.iter().count())
            .sum::<usize>();
    e.receive(frame, None, out).unwrap();
    assert_eq!(e.d().height, height);
    let now = e.d().round;
    let jump = if now == round {
        None
    } else {
        e.d().entry.map(|entry| e.group(entry))
    };
    let (target, proof) = match jump {
        Some(group) => {
            let CertKind::Jump { round } = group.kind else {
                panic!("expected a jump certificate")
            };
            (round.to_string(), vote_rows(group.votes.iter()))
        }
        None => ("-".into(), "-".into()),
    };
    let after = vote_rows(table(e));
    let tally = |votes: &[Option<Vote>]| {
        let weight: u64 = votes
            .iter()
            .flatten()
            .map(|vote| weights[vote.content.signer as usize])
            .sum();
        let total: u128 = weights.iter().map(|&weight| u128::from(weight)).sum();
        (weight, u128::from(weight) * 3 > total * 2)
    };
    let (pv, pv_quorum) = tally(&e.pv);
    let (pc, pc_quorum) = tally(&e.pc);
    println!(
        "TALLY_AUDIT Receive {height} {round} {started} {local} {powers} {own} {before} {admitted} \
         {positions} {now} {target} {proof} {after} {pv} {pv_quorum} {pc} {pc_quorum}"
    );
}
