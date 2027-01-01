//! The signatures of certificates that came without them (`bft_sync`), asked for by vote and signers,
//! and when a node gives up on a proof and asks.
//!
//! `CERT_SIGNATURES_REQ` names certificates by their vote and signers.
//! `CERT_SIGNATURES` answers with those of them the sender has the signatures of.

use std::time::{Duration, Instant};

use zcash_primitives::bft::{BftHeight64, Certificate, FatPointerToTFC, FAT_POINTER_LEN};
use zebra_chain::block::Hash;

use super::bft_sync::{Reader, WireDecision, DECISIONS_MESSAGE_BUDGET};
use super::{PACKET_TYPE_CERT_SIGNATURES, PACKET_TYPE_CERT_SIGNATURES_REQ};

/// Most certificates one request names. Looking one up reads a row of the database.
pub const MAX_CERTIFICATES_ASKED: usize = 16;

/// How long the next height waits for a proof before its signatures are asked for.
const PROOF_WAIT: Duration = Duration::from_secs(20);
/// How long a peer has to answer before another is asked.
const ASK_AGAIN: Duration = Duration::from_secs(5);
/// How long signatures are asked for before the decisions are fetched again whole. A peer can send
/// signers, or a digest, of its own making for a decision's certificate, which no signatures have.
const SIGNATURES_WAIT: Duration = Duration::from_secs(30);
/// How long after a proof was missing decisions are fetched whole.
const IN_FULL: Duration = Duration::from_secs(120);

/// A certificate's [`FatPointerToTFC::vote_and_signers`].
pub type CertificateId = [u8; FAT_POINTER_LEN];

/// The number of certificates (u8), then the vote and signers of each.
pub fn signatures_request_packet(wanted: &[CertificateId]) -> Vec<u8> {
    debug_assert!((1..=MAX_CERTIFICATES_ASKED).contains(&wanted.len()));
    let mut out = vec![PACKET_TYPE_CERT_SIGNATURES_REQ, wanted.len() as u8];
    for certificate in wanted {
        out.extend_from_slice(certificate);
    }
    out
}

/// `body` is the message after its type byte. `None` when malformed or carrying trailing bytes.
pub fn read_signatures_request(body: &[u8]) -> Option<Vec<CertificateId>> {
    let mut r = Reader(body);
    let n = usize::from(r.take(1)?[0]);
    if n == 0 || n > MAX_CERTIFICATES_ASKED {
        return None;
    }
    let mut wanted = Vec::with_capacity(n);
    for _ in 0..n {
        wanted.push(r.take(FAT_POINTER_LEN)?.try_into().ok()?);
    }
    r.0.is_empty().then_some(wanted)
}

/// The number of certificates (u8), then the fat pointer of each with its signatures, after its u32
/// LE length. It stops before the one that would pass the byte budget, and takes no more from
/// `certificates` than it needs to. `None` if there are none.
pub fn signatures_packet(certificates: impl IntoIterator<Item = FatPointerToTFC>) -> Option<Vec<u8>> {
    let mut out = vec![PACKET_TYPE_CERT_SIGNATURES, 0];
    for certificate in certificates.into_iter().take(MAX_CERTIFICATES_ASKED) {
        let bytes = certificate.to_bytes();
        if out[1] > 0 && out.len() + 4 + bytes.len() > DECISIONS_MESSAGE_BUDGET {
            break;
        }
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&bytes);
        out[1] += 1;
    }
    (out[1] > 0).then_some(out)
}

/// The certificates in a `CERT_SIGNATURES` body. Nothing about them is checked but their encoding:
/// each is used only for the certificate it is the same as.
pub fn read_signatures(body: &[u8]) -> Option<Vec<FatPointerToTFC>> {
    let mut r = Reader(body);
    let n = usize::from(r.take(1)?[0]);
    if n == 0 || n > MAX_CERTIFICATES_ASKED {
        return None;
    }
    let mut certificates = Vec::with_capacity(n);
    for _ in 0..n {
        let len = r.u32()? as usize;
        certificates.push(FatPointerToTFC::try_from_bytes(r.take(len)?)?);
    }
    r.0.is_empty().then_some(certificates)
}

/// The certificates of `decisions`, each its own and its parent's, that are without their
/// signatures, each once, the first few of them.
pub fn certificates_without_signatures<'a>(decisions: impl IntoIterator<Item = &'a WireDecision>) -> Vec<CertificateId> {
    let mut wanted: Vec<CertificateId> = Vec::new();
    for decision in decisions {
        for pointer in [&decision.block.previous_block_fat_ptr, &decision.fat_pointer] {
            let id = pointer.vote_and_signers();
            if pointer.certificate.holds_signatures() || wanted.contains(&id) {
                continue;
            }
            wanted.push(id);
            if wanted.len() == MAX_CERTIFICATES_ASKED {
                return wanted;
            }
        }
    }
    wanted
}

/// Puts `signed` in the place of each certificate of `decisions` that is the same one without its
/// signatures. How many there were.
pub fn fill_in_signatures<'a>(decisions: impl IntoIterator<Item = &'a mut WireDecision>, signed: &[FatPointerToTFC]) -> usize {
    let mut filled = 0;
    for decision in decisions {
        for pointer in [&mut decision.block.previous_block_fat_ptr, &mut decision.fat_pointer] {
            if pointer.certificate.holds_signatures() {
                continue;
            }
            if let Some(signed) = signed.iter().find(|signed| signed.is_same(pointer)) {
                *pointer = signed.clone();
                filled += 1;
            }
        }
    }
    filled
}

/// What to do about a next height whose certificates have neither a proof nor signatures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Wait,
    /// Ask a peer for the signatures.
    AskForSignatures,
    /// Drop the decisions that are without signatures, to be fetched whole.
    FetchInFull,
}

struct Waiting {
    height: BftHeight64,
    since: Instant,
    asking_since: Option<Instant>,
    asked_at: Option<Instant>,
}

/// When a node that syncs by proofs falls back to signatures, so that no missing proof stops it.
#[derive(Default)]
pub struct Fallback {
    waiting: Option<Waiting>,
    in_full_until: Option<Instant>,
}

impl Fallback {
    /// Whether decisions are to be fetched with their signatures.
    pub fn is_in_full(&self, now: Instant) -> bool {
        self.in_full_until.is_some_and(|until| now < until)
    }

    /// Whether signatures were asked for that may still come.
    pub fn is_asking(&self) -> bool {
        self.waiting.as_ref().is_some_and(|waiting| waiting.asking_since.is_some())
    }

    /// An answer brought signatures that were wanted: more may be asked for at once.
    pub fn on_signatures(&mut self) {
        if let Some(waiting) = &mut self.waiting {
            waiting.asked_at = None;
        }
    }

    /// `lacking`: the next height, if its decision is here and lacks both. `may_be_proven`: whether a
    /// proof may cover it, as far as is known. One past the end of the proofs is not waited for.
    pub fn step(&mut self, lacking: Option<BftHeight64>, may_be_proven: bool, now: Instant) -> Step {
        let Some(height) = lacking else {
            self.waiting = None;
            return Step::Wait;
        };
        let in_full = self.is_in_full(now);
        if self.waiting.as_ref().is_none_or(|waiting| waiting.height != height) {
            self.waiting = Some(Waiting { height, since: now, asking_since: None, asked_at: None });
        }
        let waiting = self.waiting.as_mut().unwrap();
        if waiting.asking_since.is_none() && may_be_proven && !in_full && now < waiting.since + PROOF_WAIT {
            return Step::Wait;
        }
        let asking_since = *waiting.asking_since.get_or_insert(now);
        self.in_full_until = Some(now + IN_FULL);
        if now >= asking_since + SIGNATURES_WAIT {
            self.waiting = None;
            return Step::FetchInFull;
        }
        if waiting.asked_at.is_some_and(|asked_at| now < asked_at + ASK_AGAIN) {
            return Step::Wait;
        }
        waiting.asked_at = Some(now);
        Step::AskForSignatures
    }
}

/// The same for PoW blocks, whose signatures are only fetched with their block.
#[derive(Default)]
pub struct BlockFallback {
    waiting: Option<(Hash, Instant)>,
    in_full_until: Option<Instant>,
}

impl BlockFallback {
    /// Whether blocks are to be fetched with their signatures.
    pub fn is_in_full(&self, now: Instant) -> bool {
        self.in_full_until.is_some_and(|until| now < until)
    }

    /// `lacking`: the lowest block that could be committed but for a proof of its certificate.
    /// `may_be_proven` is as in [`Fallback::step`]. Whether to drop the blocks that are without
    /// signatures, to be fetched whole.
    pub fn step(&mut self, lacking: Option<Hash>, may_be_proven: bool, now: Instant) -> bool {
        let Some(hash) = lacking else {
            self.waiting = None;
            return false;
        };
        let since = match self.waiting {
            Some((waiting, since)) if waiting == hash => since,
            _ => now,
        };
        self.waiting = Some((hash, since));
        if may_be_proven && !self.is_in_full(now) && now < since + PROOF_WAIT {
            return false;
        }
        self.waiting = None;
        self.in_full_until = Some(now + IN_FULL);
        true
    }
}

/// How long a node that keeps all signatures is without the next height before it says so, and how long
/// until it says so again.
const SAY_WAITING: Duration = Duration::from_secs(60);

/// When to say that the next height does not come.
#[derive(Default)]
pub struct Overdue {
    waiting: Option<(u64, Instant)>,
}

impl Overdue {
    /// `next`: the next height, if a peer has it and this node does not.
    pub fn step(&mut self, next: Option<u64>, now: Instant) -> bool {
        let since = match (next, self.waiting) {
            (Some(height), Some((waiting, since))) if waiting == height => since,
            _ => now,
        };
        let is_overdue = now >= since + SAY_WAITING;
        self.waiting = next.map(|height| (height, if is_overdue { now } else { since }));
        is_overdue
    }
}

/// What peers have sent of certificates' signatures since this node started.
#[derive(Default)]
pub struct SignaturesReceived {
    certificates: u64,
    bytes: u64,
    /// When this was last logged, and the count then.
    logged: Option<(Instant, u64)>,
}

impl SignaturesReceived {
    pub fn count(&mut self, certificate: &Certificate) {
        if certificate.holds_signatures() && !certificate.is_empty() {
            self.certificates += 1;
            self.bytes += certificate.serialized_size() as u64;
        }
    }

    /// Logs the count at the start, and then once a second at most when it has changed.
    pub fn log(&mut self, now: Instant) {
        if self.logged.is_none_or(|(at, certificates)| certificates != self.certificates && now >= at + Duration::from_secs(1)) {
            self.logged = Some((now, self.certificates));
            tracing::info!(name: "proofs.signatures_received", certificates = self.certificates, bytes = self.bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use rand::{rngs::StdRng, Rng, RngExt, SeedableRng};
    use zcash_primitives::bft::{
        scheme::TaggedSignature, BftHeight, BlockHeight64, TFCHash, CERTIFICATE_SEATS, TFC,
    };
    use zcash_primitives::block::{BlockHash, BlockHeaderData as BcBlockHeader};

    use super::super::bft_sync::{
        bft_decisions_packet, bft_decisions_without_signatures_packet, read_bft_decisions, read_bft_decisions_without_signatures,
    };
    use super::*;

    fn seeded() -> StdRng {
        let seed = std::env::var("CERTIFICATE_SYNC_SEED").ok().map_or_else(rand::random, |seed| seed.parse().unwrap());
        eprintln!("CERTIFICATE_SYNC_SEED={seed}");
        StdRng::seed_from_u64(seed)
    }

    fn any_bytes<const N: usize>(rng: &mut StdRng) -> [u8; N] {
        let mut bytes = [0; N];
        rng.fill_bytes(&mut bytes);
        bytes
    }

    /// Signed by nobody one time in eight.
    fn any_certificate(rng: &mut StdRng) -> Certificate {
        let density = if rng.random_ratio(1, 8) { 0.0 } else { rng.random_range(0.01..0.3) };
        let signers: Vec<usize> = (0..CERTIFICATE_SEATS).filter(|_| rng.random_bool(density)).collect();
        Certificate::from_signers(signers.into_iter().map(|at| (at, TaggedSignature::ed25519(any_bytes(rng))))).unwrap()
    }

    fn any_pointer(rng: &mut StdRng) -> FatPointerToTFC {
        FatPointerToTFC::from_parts(TFCHash(any_bytes(rng)), BftHeight64(rng.random()), rng.random_range(0..9), any_certificate(rng))
    }

    /// Consecutive decisions, each carrying the certificate of the one before.
    fn any_decisions(rng: &mut StdRng) -> Vec<WireDecision> {
        let first = rng.random_range(1..1000u32);
        let parent = any_certificate(rng);
        let mut parent = FatPointerToTFC::from_parts(TFCHash(any_bytes(rng)), BftHeight64::from(BftHeight(first - 1)), rng.random_range(0..9), parent);
        (first..first + rng.random_range(1..6))
            .map(|height| {
                let headers = (0..rng.random_range(1..4))
                    .map(|_| BcBlockHeader {
                        version: 4,
                        prev_block: BlockHash(any_bytes(rng)),
                        merkle_root: any_bytes(rng),
                        final_sapling_root: any_bytes(rng),
                        time: rng.random(),
                        bits: rng.random(),
                        nonce: any_bytes(rng),
                        solution: vec![7; 1344],
                    })
                    .collect();
                let block = TFC {
                    version: 0,
                    height: BftHeight(height),
                    previous_block_fat_ptr: parent.clone(),
                    fat_pointer_history_root: [0; 32],
                    headers,
                    slashforks: Vec::new(),
                    do_not_include_until_bc_height: BlockHeight64(rng.random()),
                };
                let height = BftHeight64::from(BftHeight(height));
                parent = FatPointerToTFC::from_parts(block.blake3_hash(), height, rng.random_range(0..9), any_certificate(rng));
                WireDecision { height, block, fat_pointer: parent.clone() }
            })
            .collect()
    }

    fn items(decisions: &[WireDecision]) -> impl Iterator<Item = (BftHeight64, &TFC, &FatPointerToTFC)> {
        decisions.iter().map(|d| (d.height, &d.block, &d.fat_pointer))
    }

    /// Decisions sent without signatures come out with the hashes and signers they had and never pass
    /// as signed; their signatures make them what they were, and another set by the same signers does
    /// not where a TFC has the digest of the first; and a message changed anywhere is refused or reads
    /// as exactly what it says.
    #[test]
    fn decisions_without_signatures_are_the_same_decisions_and_can_be_made_whole() {
        let mut rng = seeded();
        let (mut withheld, mut refused, mut read_changed) = (0, 0, 0);
        for _ in 0..1_500 {
            let whole = any_decisions(&mut rng);
            let packet = bft_decisions_without_signatures_packet(items(&whole));
            let mut decisions = read_bft_decisions_without_signatures(&packet[1..]).unwrap();
            assert_eq!(decisions.len(), whole.len());
            // Encoded again without the signatures, they are the same bytes.
            assert_eq!(bft_decisions_without_signatures_packet(items(&decisions)), packet);
            for (without, with) in decisions.iter().zip(&whole) {
                assert_eq!(without.height, with.height);
                assert_eq!(without.block.blake3_hash(), with.block.blake3_hash());
                for (without, with) in [
                    (&without.fat_pointer, &with.fat_pointer),
                    (&without.block.previous_block_fat_ptr, &with.block.previous_block_fat_ptr),
                ] {
                    assert!(without.is_same(with) && with.is_same(without));
                    assert_eq!(without.certificate.len(), with.certificate.len());
                    assert_eq!(without.certificate.holds_signatures(), with.certificate.is_empty());
                    assert_eq!(without == with, with.certificate.is_empty());
                    if !with.certificate.is_empty() {
                        withheld += 1;
                        assert!(without.certificate.write(Vec::new()).is_err());
                        assert!(without.certificate.iter().next().is_none());
                        assert!(Certificate::from_parts(*without.certificate.signer_bitmap(), Vec::new()).is_none());
                    }
                }
            }
            assert_eq!(read_bft_decisions(&bft_decisions_packet(items(&whole))[1..]).as_ref(), Some(&whole));

            // Made whole again by asking until nothing is wanted.
            while let wanted @ [_, ..] = &certificates_without_signatures(&decisions)[..] {
                assert_eq!(read_signatures_request(&signatures_request_packet(wanted)[1..]).as_deref(), Some(wanted));
                let held = whole.iter().flat_map(|d| [&d.block.previous_block_fat_ptr, &d.fat_pointer]);
                let mut answer: Vec<FatPointerToTFC> = held.filter(|pointer| wanted.contains(&pointer.vote_and_signers())).cloned().collect();
                answer.insert(rng.random_range(0..=answer.len()), any_pointer(&mut rng));
                let mut signed_again = whole[rng.random_range(0..whole.len())].block.previous_block_fat_ptr.clone();
                let positions: Vec<usize> = signed_again.certificate.positions().collect();
                signed_again.certificate =
                    Certificate::from_signers(positions.into_iter().map(|at| (at, TaggedSignature::ed25519(any_bytes(&mut rng))))).unwrap();
                answer.insert(0, signed_again);
                assert!(answer.len() <= MAX_CERTIFICATES_ASKED);
                let read = read_signatures(&signatures_packet(answer.clone()).unwrap()[1..]).unwrap();
                assert_eq!(read, answer);
                assert!(fill_in_signatures(&mut decisions, &read) > 0);
            }
            assert_eq!(decisions, whole);

            let mut body = packet[1..].to_vec();
            match rng.random_range(0..3) {
                0 => {
                    let at = rng.random_range(0..body.len());
                    body[at] ^= 1 << rng.random_range(0..8);
                }
                1 => body.truncate(rng.random_range(0..body.len())),
                _ => body.push(rng.random()),
            }
            match read_bft_decisions_without_signatures(&body) {
                None => refused += 1,
                Some(read) => {
                    read_changed += 1;
                    assert_eq!(&bft_decisions_without_signatures_packet(items(&read))[1..], &body[..]);
                }
            }
        }
        assert!(withheld > 3_000 && refused > 500 && read_changed > 50, "withheld {withheld}, refused {refused}, read {read_changed}");
    }

    #[test]
    fn a_changed_signatures_message_is_refused_or_reads_as_exactly_what_it_says() {
        let mut rng = seeded();
        let (mut refused, mut read_changed) = (0, 0);
        for _ in 0..20_000 {
            let request = rng.random::<bool>();
            let packet = if request {
                let wanted: Vec<CertificateId> = (0..rng.random_range(1..=MAX_CERTIFICATES_ASKED))
                    .map(|_| any_bytes(&mut rng))
                    .collect();
                signatures_request_packet(&wanted)
            } else {
                let certificates: Vec<FatPointerToTFC> = (0..rng.random_range(1..5)).map(|_| any_pointer(&mut rng)).collect();
                signatures_packet(certificates).unwrap()
            };
            let mut body = packet[1..].to_vec();
            match rng.random_range(0..4) {
                0 => {
                    let at = rng.random_range(0..body.len());
                    body[at] ^= 1 << rng.random_range(0..8);
                }
                1 => body.truncate(rng.random_range(0..body.len())),
                2 => body[0] = rng.random(),
                _ => body.push(rng.random()),
            }
            let read = if request {
                read_signatures_request(&body).map(|wanted| signatures_request_packet(&wanted))
            } else {
                read_signatures(&body).map(|certificates| signatures_packet(certificates).unwrap())
            };
            match read {
                None => refused += 1,
                Some(again) => {
                    read_changed += 1;
                    assert_eq!(again[1..], body[..]);
                }
            }
        }
        assert!(refused > 5_000 && read_changed > 1_000, "refused {refused}, read {read_changed}");
    }

    /// Whatever proofs and signatures come or stay away, a height is never held longer than the
    /// waits add up to, no peer is asked before a proof had its time, and requests keep apart.
    #[test]
    fn a_missing_proof_never_holds_a_height_for_long() {
        let mut rng = seeded();
        let (mut proven, mut filled, mut refetched) = (0, 0, 0);
        for _ in 0..500 {
            let start = Instant::now();
            let mut now = start;
            let mut fallback = Fallback::default();
            let (proof_odds, signature_odds) = (rng.random_range(0.0..0.05), rng.random_range(0.0..0.3));
            for height in 0..rng.random_range(1..12) {
                let height = BftHeight64(height);
                let since = now;
                let was_in_full = fallback.is_in_full(now);
                let may_be_proven = rng.random_bool(0.8);
                let mut last_ask = None::<Instant>;
                loop {
                    if rng.random_bool(proof_odds) {
                        proven += 1;
                        break;
                    }
                    match fallback.step(Some(height), may_be_proven, now) {
                        Step::Wait => {}
                        Step::AskForSignatures => {
                            assert!(was_in_full || !may_be_proven || now >= since + PROOF_WAIT);
                            assert!(last_ask.is_none_or(|last| now >= last + ASK_AGAIN));
                            assert!(fallback.is_asking() && fallback.is_in_full(now));
                            last_ask = Some(now);
                            if rng.random_bool(signature_odds) {
                                fallback.on_signatures();
                                filled += 1;
                                break;
                            }
                        }
                        Step::FetchInFull => {
                            assert!(last_ask.is_some() && fallback.is_in_full(now) && !fallback.is_asking());
                            refetched += 1;
                            break;
                        }
                    }
                    assert!(now <= since + PROOF_WAIT + SIGNATURES_WAIT + Duration::from_secs(4), "held too long");
                    now += Duration::from_millis(rng.random_range(1..2000));
                }
                if rng.random_ratio(1, 10) {
                    assert_eq!(fallback.step(None, true, now), Step::Wait);
                    assert!(!fallback.is_asking());
                    now += Duration::from_secs(rng.random_range(0..700));
                }
            }
        }
        assert!(proven > 100 && filled > 100 && refetched > 100, "proven {proven}, filled {filled}, refetched {refetched}");
    }
}
