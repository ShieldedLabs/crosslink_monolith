//! Single-certificate admission at a fixed height and roster.
//! Authentication and the observed body digest are supplied by the caller.

type Id = [u8; 32];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Subject {
    pub height: u64,
    pub round: u64,
    pub value: Id,
}

#[derive(Clone, Copy, Debug)]
pub struct Ballot {
    pub subject: Option<Subject>,
    pub signer: usize,
    pub authenticated_precommit: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Proposal {
    pub subject: Subject,
    pub signed_header: Id,
    pub authenticated: bool,
    pub body_digest: Id,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Admission {
    pub proposal: Subject,
    pub signed_header: Id,
    pub signers: Vec<usize>,
    pub ready: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Rejection {
    Proposal,
    Certificate,
    Ballot,
    Quorum,
}

pub fn admit(
    height: u64,
    weights: [u64; 4],
    proposal: Option<Proposal>,
    certificate: Option<Subject>,
    ballots: &[Ballot],
    validated: bool,
) -> Result<Admission, Rejection> {
    let proposal = proposal
        .filter(|p| {
            p.authenticated && p.subject.height == height && p.body_digest == p.subject.value
        })
        .ok_or(Rejection::Proposal)?;
    if certificate != Some(proposal.subject) {
        return Err(Rejection::Certificate);
    }
    let mut signers = [false; 4];
    for ballot in ballots {
        if !ballot.authenticated_precommit || ballot.subject != certificate {
            return Err(Rejection::Ballot);
        }
        let seen = signers.get_mut(ballot.signer).ok_or(Rejection::Ballot)?;
        if std::mem::replace(seen, true) {
            return Err(Rejection::Ballot);
        }
    }
    let signed: u128 = weights
        .into_iter()
        .zip(signers)
        .filter_map(|(weight, seen)| seen.then_some(u128::from(weight)))
        .sum();
    let total: u128 = weights.into_iter().map(u128::from).sum();
    if 3 * signed <= 2 * total {
        return Err(Rejection::Quorum);
    }
    Ok(Admission {
        proposal: proposal.subject,
        signed_header: proposal.signed_header,
        signers: signers
            .into_iter()
            .enumerate()
            .filter_map(|(seat, seen)| seen.then_some(seat))
            .collect(),
        ready: validated,
    })
}
