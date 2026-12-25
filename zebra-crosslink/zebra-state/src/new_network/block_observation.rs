//! Diagnostic for a requested block in a single observed session. Request
//! initiation is local. Nothing here attests to packet transmission, identity,
//! provenance, or whether an older request caused the matching response.
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Request {
    at: Instant,
    session: [u8; 64],
}

impl Request {
    pub(crate) fn start(
        at: Instant,
        session: Option<[u8; 64]>,
        synthetic: bool,
        partial: bool,
    ) -> Option<Self> {
        if synthetic || partial {
            return None;
        }
        Some(Self {
            at,
            session: session?,
        })
    }

    pub(crate) fn completed(self, session: [u8; 64]) -> Option<Self> {
        (self.session == session).then_some(self)
    }

    pub(crate) fn committed(
        self,
        current: Option<[u8; 64]>,
        trusted: bool,
        success: bool,
        latest: &mut Option<Instant>,
    ) {
        if success && !trusted && current == Some(self.session) {
            *latest = (*latest).max(Some(self.at));
        }
    }
}

pub(crate) fn fresh(request: Option<Instant>, now: Instant, window: Duration) -> bool {
    request
        .and_then(|at| now.checked_duration_since(at))
        .is_some_and(|age| age < window)
}
