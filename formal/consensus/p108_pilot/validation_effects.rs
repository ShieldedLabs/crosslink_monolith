//! Host-effect reference for one height with a single validation in flight.
//! Inputs supply live current and pending acquisitions and successful replies.
//! A pending acquisition already has authenticated decision evidence.

pub type HeaderId = [u8; 32];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestId {
    pub height: u64,
    pub header: HeaderId,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Live {
    pub current: Option<RequestId>,
    pub pending: Option<RequestId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Completion {
    Unchanged,
    Validated(RequestId),
    Decided(RequestId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decision {
    Ready(RequestId),
    Pushed(RequestId),
    Acknowledged,
}

#[derive(Default)]
pub struct Machine {
    live: Live,
    outstanding: Option<RequestId>,
    decision: Option<Decision>,
}

impl Machine {
    pub fn set_live(&mut self, live: Live) {
        self.live = live;
    }

    pub fn submit(&mut self, id: RequestId) -> Result<(), &'static str> {
        if self.outstanding.is_some() {
            return Err("validation already outstanding");
        }
        if self.decision.is_some() {
            return Err("validation submitted after decision");
        }
        if self.live.current != Some(id) && self.live.pending != Some(id) {
            return Err("validation submitted for an acquisition that is not live");
        }
        self.outstanding = Some(id);
        Ok(())
    }

    pub fn complete(&mut self, id: RequestId) -> Result<Completion, &'static str> {
        if self.outstanding != Some(id) {
            return Err("validation reply differs from submitted identity");
        }
        self.outstanding = None;
        if self.live.pending == Some(id) {
            self.decision = Some(Decision::Ready(id));
            return Ok(Completion::Decided(id));
        }
        if self.live.current == Some(id) {
            return Ok(Completion::Validated(id));
        }
        Ok(Completion::Unchanged)
    }

    pub fn push(&mut self, id: RequestId) -> Result<(), &'static str> {
        if self.decision != Some(Decision::Ready(id)) {
            return Err("decision push requires a matching unpushed decision");
        }
        self.decision = Some(Decision::Pushed(id));
        Ok(())
    }

    pub fn acknowledge(&mut self, id: RequestId) -> Result<(), &'static str> {
        if self.decision != Some(Decision::Pushed(id)) {
            return Err("decision acknowledgement requires a matching outstanding push");
        }
        self.decision = Some(Decision::Acknowledged);
        Ok(())
    }

    pub fn finish(&self) -> Result<(), &'static str> {
        if self.outstanding.is_some() {
            return Err("validation still outstanding");
        }
        if matches!(
            self.decision,
            Some(Decision::Ready(_) | Decision::Pushed(_))
        ) {
            return Err("decision callback incomplete");
        }
        Ok(())
    }
}
