//! Opt-in Tenderlink observations for a single ordinary frame, after admission
//! and before the next vote or timeout. Value aliases are local to one frame.

use super::lines::Lines;
use std::{collections::HashMap, sync::LazyLock};

static TRACE: LazyLock<Lines> = LazyLock::new(|| Lines::open("TALLY_TRACE", "Tally 1"));

pub fn enabled() -> bool {
    TRACE.enabled()
}

/// A frame never includes key material, signatures or the proposal body.
pub struct Frame {
    values: HashMap<[u8; 32], usize>,
    before: String,
    pub round: u64,
}

/// Height, round, phase, signer index, value (None for nil).
pub type Ballot = (u64, u64, &'static str, u32, Option<[u8; 32]>);

fn list(items: impl Iterator<Item = String>) -> String {
    let s = items.collect::<Vec<_>>().join(",");
    if s.is_empty() {
        "-".into()
    } else {
        s
    }
}

impl Frame {
    pub fn new(
        height: u64,
        round: u64,
        started: bool,
        me: Option<usize>,
        weights: impl Iterator<Item = u64>,
    ) -> Self {
        let who = me.map_or_else(|| "-".into(), |s| s.to_string());
        let powers = list(weights.map(|w| w.to_string()));
        Self {
            values: HashMap::new(),
            before: format!("Receive {height} {round} {started} {who} {powers}"),
            round,
        }
    }

    fn encode(&mut self, votes: impl Iterator<Item = Ballot>) -> String {
        list(votes.map(|(h, r, kind, signer, id)| {
            let next = self.values.len() + 1;
            let tag = id.map_or(0, |id| *self.values.entry(id).or_insert(next));
            format!("{h}:{r}:{kind}:{signer}:{tag}")
        }))
    }

    pub fn inputs(
        mut self,
        own: impl Iterator<Item = Ballot>,
        rows: impl Iterator<Item = Ballot>,
        accepted: impl Iterator<Item = Ballot>,
        positions: usize,
    ) -> Self {
        for s in [
            self.encode(own),
            self.encode(rows),
            self.encode(accepted),
            positions.to_string(),
        ] {
            self.before.push(' ');
            self.before.push_str(&s);
        }
        self
    }

    pub fn finish(
        mut self,
        round: u64,
        target: Option<u64>,
        proof: impl Iterator<Item = Ballot>,
        rows: impl Iterator<Item = Ballot>,
        tallies: [(u64, bool); 2],
    ) {
        TRACE.record(|| {
            let jump = target.map_or_else(|| "-".into(), |r| r.to_string());
            let cert = self.encode(proof);
            let table = self.encode(rows);
            let [(pv, pv_ok), (pc, pc_ok)] = tallies;
            format!(
                "{} {round} {jump} {cert} {table} {pv} {pv_ok} {pc} {pc_ok}",
                self.before
            )
        });
    }
}
