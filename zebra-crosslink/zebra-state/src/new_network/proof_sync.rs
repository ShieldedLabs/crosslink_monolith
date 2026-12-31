//! Proofs of certificates as sync data: one proof that quorums signed up to eight certificates,
//! sent so that the receiver can take those certificates without their signatures.
//!
//! There are two chains of certificates, each proven by itself:
//! - [`Chain::Tfc`]: the certificate of each TFC, as the next TFC carries it. Entry `h` is the
//!   certificate of BFT height `h`.
//!   The genesis TFC has no signers, so entries start at 1.
//! - [`Chain::Pow`]: the certificates in final PoW blocks' fat pointers. Entry `i`, from 0, belongs
//!   to the `i`th block that names a newer TFC than its parent does, past the genesis TFC.
//!
//! A proof is checked against the statements that travel with it
//! ([`statement`](zcash_primitives::bft::proof_input::statement)). The receiver then keeps the
//! statements in [`ProvenStatements`]. Later, when its own chain gives it a certificate's roster,
//! it computes the certificate's statement itself and looks it up. It cannot compute eight ahead,
//! because each height's roster depends on the TFCs before it.
//!
//! A certificate is valid by its signatures, or by a proven statement where this node has it without
//! them ([`judge`]). With neither it is undetermined, and waits for one of the two.

use std::collections::{HashSet, VecDeque};
use std::sync::{LazyLock, Mutex};

use zcash_primitives::bft::proof_input::{self, STATEMENT_BYTES};
use zcash_primitives::bft::{BftHeight64, FatPointerToTFC, PubKeyID};

use super::bft::{certificate_is_valid, names_quorum, VotingRoster};
use super::bft_sync::Reader;

pub type Statement = [u8; STATEMENT_BYTES];

/// Most certificates one proof covers: what the prover's `merge` joins.
pub const MAX_STATEMENTS: usize = 8;
/// Largest proof taken from a peer. The transport's message limit is 4 MiB.
pub const MAX_PROOF_BYTES: usize = 2 << 20;

/// Statements kept: many times what a syncing node asks to have proven ahead of its own entries.
const STATEMENTS_KEPT: usize = 1024;

/// The statements this node has seen proven since it started. The verifier thread fills it.
pub(super) static PROVEN: LazyLock<Mutex<ProvenStatements>> = LazyLock::new(|| Mutex::new(ProvenStatements::new(STATEMENTS_KEPT)));

/// Where a statement holds its vote's BFT height, after the namespace and the TFC hash.
const HEIGHT_AT: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Chain {
    Tfc,
    Pow,
}

impl Chain {
    fn to_byte(self) -> u8 {
        match self {
            Chain::Tfc => 0,
            Chain::Pow => 1,
        }
    }

    fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Chain::Tfc),
            1 => Some(Chain::Pow),
            _ => None,
        }
    }
}

/// A proof of the entries of `chain` from `first` on, one for each statement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CertificateProof {
    pub chain: Chain,
    pub first: u64,
    pub statements: Vec<Statement>,
    pub proof: Vec<u8>,
}

fn statement_height(statement: &Statement) -> u64 {
    u64::from_le_bytes(statement[HEIGHT_AT..HEIGHT_AT + 8].try_into().unwrap())
}

impl CertificateProof {
    /// Whether the statements can be the entries they are sent as: TFC entries are at their own
    /// BFT heights, and each PoW entry names a newer TFC than the one before it.
    fn is_well_formed(&self) -> bool {
        let n = self.statements.len();
        if n == 0 || n > MAX_STATEMENTS || self.proof.is_empty() || self.proof.len() > MAX_PROOF_BYTES {
            return false;
        }
        if self.first.checked_add(n as u64).is_none() {
            return false;
        }
        match self.chain {
            Chain::Tfc => self.statements.iter().zip(self.first..).all(|(statement, height)| statement_height(statement) == height),
            Chain::Pow => self.statements.windows(2).all(|pair| statement_height(&pair[0]) < statement_height(&pair[1])),
        }
    }
}

/// Asks for a proof that covers entry `index` of `chain`.
pub fn proof_request_packet(packet_type: u8, chain: Chain, index: u64) -> Vec<u8> {
    let mut out = vec![packet_type, chain.to_byte()];
    out.extend_from_slice(&index.to_le_bytes());
    out
}

/// `body` is the message after its type byte. `None` when malformed or carrying trailing bytes.
pub fn read_proof_request(body: &[u8]) -> Option<(Chain, u64)> {
    let mut r = Reader(body);
    let chain = Chain::from_byte(r.take(1)?[0])?;
    let index = r.u64()?;
    r.0.is_empty().then_some((chain, index))
}

/// The chain (u8), first entry (u64 LE), number of statements (u8), the statements, and then the
/// proof to the end of the message.
pub fn proof_packet(packet_type: u8, proof: &CertificateProof) -> Vec<u8> {
    debug_assert!(proof.is_well_formed());
    let mut out = Vec::with_capacity(11 + proof.statements.len() * STATEMENT_BYTES + proof.proof.len());
    out.extend_from_slice(&[packet_type, proof.chain.to_byte()]);
    out.extend_from_slice(&proof.first.to_le_bytes());
    out.push(proof.statements.len() as u8);
    for statement in &proof.statements {
        out.extend_from_slice(statement);
    }
    out.extend_from_slice(&proof.proof);
    out
}

/// `body` is the message after its type byte. The proof in it is unchecked.
pub fn read_proof(body: &[u8]) -> Option<CertificateProof> {
    let mut r = Reader(body);
    let chain = Chain::from_byte(r.take(1)?[0])?;
    let first = r.u64()?;
    let n = usize::from(r.take(1)?[0]);
    if n > MAX_STATEMENTS || r.0.len() > n * STATEMENT_BYTES + MAX_PROOF_BYTES {
        return None;
    }
    let statements = r.take(n * STATEMENT_BYTES)?.chunks_exact(STATEMENT_BYTES).map(|bytes| bytes.try_into().unwrap()).collect();
    let proof = CertificateProof { chain, first, statements, proof: r.0.to_vec() };
    proof.is_well_formed().then_some(proof)
}

/// The statements of the proofs this node has verified, the newest `capacity` of them.
///
/// Anyone can prove statements about keys of their own, so a peer can fill this with useless
/// ones. The cap bounds the memory that takes. A statement pushed out leaves its certificate as
/// it was before the proof came, to be proven again or taken with its signatures.
pub struct ProvenStatements {
    capacity: usize,
    held: HashSet<Statement>,
    oldest_first: VecDeque<Statement>,
}

impl ProvenStatements {
    pub fn new(capacity: usize) -> Self {
        assert!(capacity > 0);
        Self { capacity, held: HashSet::new(), oldest_first: VecDeque::new() }
    }

    /// Records `statement`, which a proof this node verified covers.
    pub fn insert(&mut self, statement: Statement) {
        if !self.held.insert(statement) {
            return;
        }
        self.oldest_first.push_back(statement);
        if self.oldest_first.len() > self.capacity {
            let oldest = self.oldest_first.pop_front().unwrap();
            self.held.remove(&oldest);
        }
    }

    pub fn contains(&self, statement: &Statement) -> bool {
        self.held.contains(statement)
    }
}

fn seats(voting: &VotingRoster) -> Vec<(PubKeyID, &tenderlink::engine::PublicKey, u64)> {
    voting.roster.iter().map(|member| (member.pub_key, &member.hot_key, member.stake)).collect()
}

/// What a proof of `fat_pointer`'s certificate shows, by this node's roster for its height. Reads
/// no signature. `None` where no proof can cover it.
pub fn statement_of(fat_pointer: &FatPointerToTFC, voting: &VotingRoster) -> Option<Statement> {
    proof_input::statement(
        &fat_pointer.vote_for_block_without_finalizer_public_key,
        fat_pointer.certificate.signer_bitmap(),
        &voting.vote_namespace,
        &seats(voting),
    )
}

/// The prover's input for `fat_pointer`'s certificate.
pub fn prover_input_of(fat_pointer: &FatPointerToTFC, voting: &VotingRoster) -> Option<Vec<u8>> {
    proof_input::prover_input(fat_pointer, &voting.vote_namespace, &seats(voting))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Valid,
    /// It names a quorum, and no proof held covers it: it needs its signatures or a proof.
    Undetermined,
    /// Wrong whatever its signatures are.
    Invalid,
}

/// What `fat_pointer`'s certificate for `height` is worth by its signers and the proofs held,
/// leaving its signatures unread.
pub fn verdict(fat_pointer: &FatPointerToTFC, height: BftHeight64, voting: &VotingRoster, proven: &ProvenStatements) -> Verdict {
    if !names_quorum(fat_pointer, height, voting) {
        Verdict::Invalid
    } else if fat_pointer.certificate.is_empty() || statement_of(fat_pointer, voting).is_some_and(|statement| proven.contains(&statement)) {
        Verdict::Valid
    } else {
        Verdict::Undetermined
    }
}

/// What `fat_pointer`'s certificate for `height` is worth: by its signatures where it has them, and
/// by the proofs this node has verified where it is without them.
pub(super) fn judge(fat_pointer: &FatPointerToTFC, height: BftHeight64, voting: &VotingRoster) -> Verdict {
    if !fat_pointer.certificate.holds_signatures() {
        verdict(fat_pointer, height, voting, &PROVEN.lock().unwrap())
    } else if certificate_is_valid(fat_pointer, height, voting) {
        Verdict::Valid
    } else {
        Verdict::Invalid
    }
}

/// Whether a quorum of `voting` can be proven: only BLINCS votes can.
pub(super) fn is_provable(voting: &VotingRoster) -> bool {
    voting.roster.iter().all(|member| matches!(member.hot_key, tenderlink::engine::PublicKey::Blincs(_)))
}

#[cfg(test)]
mod tests {
    use rand::{rngs::StdRng, Rng, RngExt, SeedableRng};
    use tenderlink::{engine::PublicKey, SortedRosterMember};
    use zcash_primitives::bft::{
        scheme::{TaggedSignature, BLINCS_PUBLIC_KEY_BYTES},
        Certificate, TFCHash, VoteNamespace,
    };

    use super::*;

    fn seeded() -> StdRng {
        let seed = std::env::var("PROOF_SYNC_SEED").ok().map_or_else(rand::random, |seed| seed.parse().unwrap());
        eprintln!("PROOF_SYNC_SEED={seed}");
        StdRng::seed_from_u64(seed)
    }

    fn any_statement(rng: &mut StdRng, height: u64) -> Statement {
        let mut statement = [0; STATEMENT_BYTES];
        rng.fill_bytes(&mut statement);
        statement[HEIGHT_AT..HEIGHT_AT + 8].copy_from_slice(&height.to_le_bytes());
        statement
    }

    fn any_proof(rng: &mut StdRng) -> CertificateProof {
        let n = rng.random_range(1..=MAX_STATEMENTS);
        let chain = if rng.random() { Chain::Tfc } else { Chain::Pow };
        let first = if rng.random_ratio(1, 8) { u64::MAX - n as u64 } else { rng.random_range(0..u64::MAX - n as u64) };
        let mut height = rng.random_range(0..1 << 40);
        let statements = (first..)
            .take(n)
            .map(|index| {
                height += rng.random_range(1..1000);
                any_statement(rng, if chain == Chain::Tfc { index } else { height })
            })
            .collect();
        let mut proof = vec![0; rng.random_range(1..600)];
        rng.fill_bytes(&mut proof);
        CertificateProof { chain, first, statements, proof }
    }

    #[test]
    fn a_changed_proof_message_is_refused_or_reads_as_exactly_what_it_says() {
        let mut rng = seeded();
        let (mut refused, mut read_changed) = (0, 0);
        for _ in 0..50_000 {
            let sent = any_proof(&mut rng);
            let packet = proof_packet(9, &sent);
            assert_eq!(read_proof(&packet[1..]), Some(sent));

            let mut body = packet[1..].to_vec();
            for _ in 0..rng.random_range(1..4) {
                // Half the changes fall in the header and the first statement's height.
                let end = if rng.random() { body.len().min(10 + HEIGHT_AT + 8) } else { body.len() };
                match rng.random_range(0..4) {
                    _ if end == 0 => {}
                    0 => body.truncate(rng.random_range(0..body.len())),
                    1 => body.extend((0..rng.random_range(1..300)).map(|_| rng.random::<u8>())),
                    2 => body[rng.random_range(0..end)] ^= 1 << rng.random_range(0..8),
                    _ => body[rng.random_range(0..end)] = rng.random(),
                }
            }
            match read_proof(&body) {
                None => refused += 1,
                Some(read) => {
                    read_changed += 1;
                    assert_eq!(&proof_packet(9, &read)[1..], &body[..]);
                    let heights: Vec<u64> = read.statements.iter().map(statement_height).collect();
                    assert!(heights.windows(2).all(|pair| pair[0] < pair[1]));
                    assert!(read.chain == Chain::Pow || (heights[0], heights.len()) == (read.first, read.statements.len()));
                }
            }
        }
        assert!(refused > 5_000 && read_changed > 5_000, "refused {refused}, read {read_changed}");
    }

    /// Changes one thing a certificate means: its vote, its signers, or the roster and namespace
    /// it is read by.
    fn change_one_thing(rng: &mut StdRng, pointer: &mut FatPointerToTFC, voting: &mut VotingRoster) {
        let n = voting.roster.len();
        let seat = rng.random_range(0..n);
        match rng.random_range(0..7) {
            0 => pointer.vote_for_block_without_finalizer_public_key[rng.random_range(0..44)] ^= 1 << rng.random_range(0..8),
            1 => {
                let signers = pointer.certificate.positions().filter(|&at| at != seat).collect::<Vec<_>>();
                let had = signers.len() < pointer.certificate.len();
                let signers = signers.into_iter().chain((!had).then_some(seat)).collect::<std::collections::BTreeSet<_>>();
                pointer.certificate = signed_by(signers);
            }
            2 => voting.vote_namespace.0[rng.random_range(0..32)] ^= 1 << rng.random_range(0..8),
            3 => voting.roster[seat].stake += 1,
            4 => voting.roster[seat].pub_key.0[rng.random_range(0..32)] ^= 1 << rng.random_range(0..8),
            5 => {
                let PublicKey::Blincs(key) = &mut voting.roster[seat].hot_key else { unreachable!() };
                key[rng.random_range(0..BLINCS_PUBLIC_KEY_BYTES)] ^= 1 << rng.random_range(0..8);
            }
            _ => {
                let mut added = voting.roster[seat].clone();
                rng.fill_bytes(&mut added.pub_key.0);
                voting.roster.push(added);
            }
        }
    }

    /// A certificate with these signers, whose signatures are junk: a verdict reads none.
    fn signed_by(signers: impl IntoIterator<Item = usize>) -> Certificate {
        Certificate::from_signers(signers.into_iter().map(|at| (at, TaggedSignature::ed25519([at as u8; 64])))).unwrap()
    }

    #[test]
    fn a_proven_statement_vouches_for_exactly_its_own_certificate() {
        let mut rng = seeded();
        let (mut valid, mut undetermined, mut invalid) = (0, 0, 0);
        for _ in 0..20_000 {
            let n = rng.random_range(1..=20);
            let roster: Vec<SortedRosterMember> = (0..n)
                .map(|_| {
                    let (mut identity, mut key) = ([0; 32], [0; BLINCS_PUBLIC_KEY_BYTES]);
                    rng.fill_bytes(&mut identity);
                    rng.fill_bytes(&mut key);
                    let stake = if rng.random() { rng.random_range(1..5) } else { rng.random_range(1..1 << 50) };
                    SortedRosterMember { pub_key: PubKeyID(identity), hot_key: PublicKey::Blincs(key), key_version: 0, stake, cumulative_stake: 0 }
                })
                .collect();
            let mut voting = VotingRoster { roster, vote_namespace: VoteNamespace(rng.random()) };
            let height = BftHeight64(rng.random_range(1..1000));
            let share = rng.random_range(0.5..1.0);
            let signers: Vec<usize> = (0..n).filter(|_| rng.random_bool(share)).collect();
            let signed: u128 = signers.iter().map(|&at| u128::from(voting.roster[at].stake)).sum();
            let total: u128 = voting.roster.iter().map(|member| u128::from(member.stake)).sum();
            let quorum = 3 * signed > 2 * total;
            let mut pointer = FatPointerToTFC::from_parts(TFCHash(rng.random()), height, rng.random_range(0..9), signed_by(signers));

            let mut proven = ProvenStatements::new(8);
            let unproven = if quorum { Verdict::Undetermined } else { Verdict::Invalid };
            assert_eq!(verdict(&pointer, height, &voting, &proven), unproven);
            let statement = statement_of(&pointer, &voting);
            assert_eq!(statement.is_some(), quorum);
            let Some(statement) = statement else {
                invalid += 1;
                continue;
            };
            proven.insert(statement);
            assert_eq!(verdict(&pointer, height, &voting, &proven), Verdict::Valid);
            assert_eq!(verdict(&pointer, height.next(), &voting, &proven), Verdict::Invalid);
            valid += 1;

            change_one_thing(&mut rng, &mut pointer, &mut voting);
            match verdict(&pointer, height, &voting, &proven) {
                Verdict::Valid => panic!("a proof of another certificate vouched for {pointer:?}"),
                Verdict::Undetermined => undetermined += 1,
                Verdict::Invalid => invalid += 1,
            }
        }
        assert!(valid > 3_000 && undetermined > 1_000 && invalid > 1_000, "valid {valid}, undetermined {undetermined}, invalid {invalid}");
    }

    #[test]
    fn the_newest_proven_statements_are_the_ones_held() {
        let mut rng = seeded();
        let (mut evicted, mut repeated) = (0, 0);
        for _ in 0..300 {
            let capacity = rng.random_range(1..40);
            let pool: Vec<Statement> = (0..rng.random_range(1..80)).map(|height| any_statement(&mut rng, height)).collect();
            let mut proven = ProvenStatements::new(capacity);
            let mut model: Vec<Statement> = Vec::new();
            for _ in 0..200 {
                let statement = pool[rng.random_range(0..pool.len())];
                proven.insert(statement);
                if model.contains(&statement) {
                    repeated += 1;
                } else {
                    model.push(statement);
                    if model.len() > capacity {
                        model.remove(0);
                        evicted += 1;
                    }
                }
                let asked = &pool[rng.random_range(0..pool.len())];
                assert_eq!(proven.contains(asked), model.contains(asked));
            }
            assert!(pool.iter().all(|statement| proven.contains(statement) == model.contains(statement)));
        }
        assert!(evicted > 1_000 && repeated > 1_000, "evicted {evicted}, repeated {repeated}");
    }
}
