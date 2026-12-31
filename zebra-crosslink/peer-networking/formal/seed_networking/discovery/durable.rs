//! One non-seed identity. Read one event per tick. Derive the retained
//! incarnation from its history, including the instant of expiry. A restart
//! resupplies durable state only. No transport or persistence code enters here.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Success(u8),
    Hearsay(u8),
    VerifiedFault,
    Restart,
    Timeout,
}

#[derive(Debug, PartialEq)]
pub struct View {
    pub last: usize,
    pub first_source: u8,
    pub recent: Vec<u8>,
    pub faults: usize,
    pub eligible_at: usize,
    pub normal: bool,
    pub recovery: bool,
}

/// Four ticks of retention, one tick of preference and two recent sources.
/// This projection has no continuous good-behavior observations.
pub fn view(history: &[Event]) -> Option<View> {
    let now = history.len().checked_sub(1)?;
    let mut successes = history.iter().enumerate().rev().filter_map(|(i, e)| {
        if let Event::Success(source) = e {
            Some((i, *source))
        } else {
            None
        }
    });
    let (last, source) = successes.next()?;
    if now - last >= 4 {
        return None;
    }
    let mut first = (last, source);
    for older in successes {
        if first.0 - older.0 >= 4 {
            break;
        }
        first = older;
    }
    let incarnation = &history[first.0..];
    let mut recent = Vec::new();
    for e in incarnation.iter().rev() {
        if let Event::Success(s) | Event::Hearsay(s) = e {
            if !recent.contains(s) {
                recent.push(*s);
            }
            if recent.len() == 2 {
                break;
            }
        }
    }
    recent.reverse();
    let faults = incarnation
        .iter()
        .filter(|&&e| e == Event::VerifiedFault)
        .count();
    let eligible_at = match incarnation.iter().rposition(|&e| e == Event::VerifiedFault) {
        None => 0,
        Some(i) => {
            first.0
                + i
                + match faults {
                    1 => 2,
                    2 => 4,
                    _ => 5,
                }
        }
    };
    Some(View {
        last,
        first_source: first.1,
        recent,
        faults,
        eligible_at,
        normal: now <= last + 1 && now >= eligible_at,
        recovery: now >= eligible_at,
    })
}
