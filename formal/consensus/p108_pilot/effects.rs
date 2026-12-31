//! Pending-effect safety automaton, separate from Rust's storage and signer.
//! A legal voting choice is supplied by the executable voting reference. Only
//! installed images authorize signing; only installed signed records authorize
//! publication. A failed backend or vote-signing operation halts the process even if it landed.
pub type Id = [u8; 32];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    pub height: u64,
    pub round: u64,
    pub value: Option<Id>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    PreRound,
    Propose,
    Prevote,
    Precommit,
    Decided,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Certificate {
    pub round: u64,
    pub value: Id,
    pub signers: Vec<usize>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub height: u64,
    pub round: u64,
    pub lock: Option<(u64, Id)>,
    pub valid: Option<u64>,
    pub phase: Phase,
    pub certificate: Option<Certificate>,
    /// Configured digest of the body bytes in the retained certified slot.
    pub body: Option<Id>,
    pub intent: Option<Choice>,
    pub own: Option<Choice>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Installed(Image),
    Sign,
    Sent(Choice),
    Failed,
    Restart(Option<Image>),
}
#[derive(Clone, Debug)]
pub struct Machine {
    pub weights: [u64; 4],
    pub durable: Option<Image>,
    pub authorized: Option<Choice>,
    pub halted: bool,
    pub signs: usize,
    pub sends: usize,
    /// A successful signing call whose result has not yet been installed.
    /// This evidence is process-local and cannot survive a restart.
    sign_ready: Option<Choice>,
}
impl Default for Machine {
    fn default() -> Self {
        Self::new([1; 4])
    }
}
impl Machine {
    pub fn new(weights: [u64; 4]) -> Self {
        assert!(weights.iter().all(|w| *w > 0));
        Self {
            weights,
            durable: None,
            authorized: None,
            halted: false,
            signs: 0,
            sends: 0,
            sign_ready: None,
        }
    }
    pub fn advance(&mut self, event: &Event, legal: Option<Choice>) -> Result<(), &'static str> {
        let mut next = self.clone();
        next.react(event, legal)?;
        *self = next;
        Ok(())
    }
    fn react(&mut self, event: &Event, legal: Option<Choice>) -> Result<(), &'static str> {
        match event {
            Event::Failed => {
                self.halted = true;
                self.sign_ready = None;
                return Ok(());
            }
            Event::Restart(image) => {
                if *image != self.durable {
                    return Err("restart changed installed state");
                }
                self.halted = false;
                self.sign_ready = None;
                return Ok(());
            }
            _ if self.halted => return Err("effect after failed operation"),
            _ => {}
        }
        match event {
            Event::Installed(image) => {
                if self
                    .durable
                    .as_ref()
                    .is_some_and(|old| (old.height, old.round) != (image.height, image.round))
                {
                    return Err("image changed fixed voting scope");
                }
                if let Some(intent) = image.intent {
                    let phase_ok = matches!(image.phase, Phase::Precommit | Phase::Decided)
                        || (intent.value.is_none() && image.phase == Phase::Prevote);
                    if !phase_ok {
                        return Err("intent outside precommit phase");
                    }
                    if (intent.height, intent.round) != (image.height, image.round) {
                        return Err("intent outside image position");
                    }
                    if Some(intent) != legal {
                        return Err("intent not authorized by voting reference");
                    }
                    if self.authorized.is_some_and(|old| old != intent) {
                        return Err("changed authorized precommit");
                    }
                    if let Some(id) = intent.value {
                        if image.lock != Some((intent.round, id))
                            || image.valid != Some(intent.round)
                            || image.certificate.is_none()
                        {
                            return Err("value intent without matching lock and evidence");
                        }
                        if image.body != Some(id) {
                            return Err("value intent without retained body");
                        }
                    }
                    if let Some(id) = intent.value {
                        let cert = image.certificate.as_ref().expect("checked certificate");
                        if cert.round != intent.round || cert.value != id {
                            return Err("certificate differs from intent");
                        }
                    }
                    self.authorized = Some(intent);
                } else if self.authorized.is_some() {
                    return Err("lost authorized intent");
                }
                if image.valid.is_some() != image.certificate.is_some() {
                    return Err("partial valid certificate");
                }
                if let Some(cert) = &image.certificate {
                    if image.valid != Some(cert.round) || cert.round > image.round {
                        return Err("invalid certificate round");
                    }
                    let mut seen = [false; 4];
                    let mut weight = 0u128;
                    for &signer in &cert.signers {
                        if signer >= 4 || seen[signer] {
                            return Err("invalid certificate signer");
                        }
                        seen[signer] = true;
                        weight += u128::from(self.weights[signer]);
                    }
                    let total: u128 = self.weights.iter().map(|&w| u128::from(w)).sum();
                    if 3 * weight <= 2 * total {
                        return Err("certificate lacks quorum");
                    }
                }
                if let Some(own) = image.own {
                    if Some(own) != image.intent {
                        return Err("signed record differs from intent");
                    }
                    if self.durable.as_ref().and_then(|d| d.own) != Some(own)
                        && self.sign_ready != Some(own)
                    {
                        return Err("signed record without signing call");
                    }
                }
                if let Some(old) = &self.durable {
                    if let Some(certified) = &old.certificate {
                        if image.certificate.as_ref().is_none_or(|next| {
                            next.round < certified.round
                                || (next.round == certified.round && next.value != certified.value)
                        }) {
                            return Err("lost or changed certified value");
                        }
                    }
                    if old.own.is_some() && old.own != image.own {
                        return Err("lost or changed signed record");
                    }
                    if old.lock.is_some() && old.lock != image.lock {
                        return Err("changed lock within fixed round");
                    }
                }
                self.durable = Some(image.clone());
                if image.own.is_some() {
                    self.sign_ready = None;
                }
            }
            Event::Sign => {
                let image = self
                    .durable
                    .as_ref()
                    .ok_or("signing without installed image")?;
                let intent = image.intent.ok_or("signing without installed intent")?;
                if image.own.is_some() {
                    return Err("signing repeated after signed record was installed");
                }
                if self.sign_ready.is_some() {
                    return Err("signing repeated before signed record was installed");
                }
                if Some(intent) != self.authorized || Some(intent) != legal {
                    return Err("signing unauthorized choice");
                }
                self.signs += 1;
                self.sign_ready = Some(intent);
            }
            Event::Sent(choice) => {
                let image = self
                    .durable
                    .as_ref()
                    .ok_or("send without installed image")?;
                if image.own != Some(*choice) || image.intent != Some(*choice) {
                    return Err("send before signed record is installed");
                }
                if !matches!(image.phase, Phase::Precommit | Phase::Decided) {
                    return Err("send before phase publication");
                }
                self.sends += 1;
            }
            Event::Failed | Event::Restart(_) => unreachable!(),
        }
        Ok(())
    }
}
