//! Proofs of certificates as sync data: one proof that a quorum signed every certificate of a list,
//! sent so that the receiver can take those certificates without their signatures.
//!
//! There are two chains of certificates, each a list with a proof of its own:
//! - [`Chain::Tfc`]: the certificate of each TFC, as the next TFC carries it. Entry `i`, from 0, is the
//!   certificate of BFT height `i + 1`, since the genesis TFC has no signers.
//! - [`Chain::Pow`]: the certificates in final PoW blocks' fat pointers. Entry `i`, from 0, belongs
//!   to the `i`th block that names a newer TFC than its parent does, past the genesis TFC.
//!
//! A list holds a [`Line`] for each certificate, the hash of its vote, roster and signers. A proof is
//! checked against the list that travels with it: the roots of the list's full blocks of
//! [`BLOCK`] lines, and the lines past them. The lines of a full block are asked for when they are
//! needed. The receiver keeps the lines in [`PROVEN`]. Later, when its own chain gives it a
//! certificate's roster, it computes the certificate's line itself and looks it up. It cannot
//! compute far ahead, because each height's roster depends on the TFCs before it.
//!
//! A certificate is valid by its signatures, or by a proven line where this node has it without
//! them ([`judge`]). With neither it is undetermined, and waits for one of the two. Which chain a line
//! was proven in does not matter: a quorum of that roster signed that vote either way.

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};

use certificate_list::{List, BLOCK, BLOCK_HEIGHT};
use zcash_primitives::bft::proof_input::{self, STATEMENT_BYTES};
use zcash_primitives::bft::{BftHeight64, FatPointerToTFC, PubKeyID};

use super::bft::{certificate_is_valid, names_quorum, VotingRoster};
use super::bft_sync::Reader;
use super::{PACKET_TYPE_CERT_LINES, PACKET_TYPE_CERT_LINES_REQ, PACKET_TYPE_CERT_PROOF, PACKET_TYPE_CERT_PROOF_REQ};

pub type Statement = [u8; STATEMENT_BYTES];
pub type Line = certificate_list::Hash;

/// Largest proof taken from a peer.
pub const MAX_PROOF_BYTES: usize = 1 << 20;
/// Most full blocks in a list taken from a peer. The transport's message limit is 4 MiB.
const MAX_BLOCKS: usize = 1 << 16;

/// The proven lines around the entries this node is at. The verifier thread fills it.
pub(super) static PROVEN: LazyLock<Mutex<ProvenLines>> = LazyLock::new(Mutex::default);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Chain {
    Tfc,
    Pow,
}

impl Chain {
    fn to_byte(self) -> u8 {
        self as u8
    }

    fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Chain::Tfc),
            1 => Some(Chain::Pow),
            _ => None,
        }
    }
}

/// A proof of the first `len` entries of a chain, with the list it is of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListProof {
    pub chain: Chain,
    pub len: u32,
    /// The BFT height of the last entry, or the height of its PoW block. The proof does not cover it.
    pub height: u32,
    /// The roots of the full blocks.
    pub blocks: Vec<Line>,
    /// The lines past the last full block.
    pub tail: Vec<Line>,
    pub proof: Vec<u8>,
}

impl ListProof {
    pub fn list(&self) -> List {
        let mut list = List::default();
        for root in &self.blocks {
            list.push_subtree(BLOCK_HEIGHT, *root).expect("the list ends at a block");
        }
        for line in &self.tail {
            list.push(*line).expect("the length is a u32");
        }
        list
    }
}

/// What one peer asks another for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// A proof of more than `have` entries.
    Proof { have: u32 },
    /// The lines of a full block.
    Lines { block: u32 },
}

pub fn request_packet(chain: Chain, ask: Ask) -> Vec<u8> {
    let (packet_type, number) = match ask {
        Ask::Proof { have } => (PACKET_TYPE_CERT_PROOF_REQ, have),
        Ask::Lines { block } => (PACKET_TYPE_CERT_LINES_REQ, block),
    };
    let mut out = vec![packet_type, chain.to_byte()];
    out.extend_from_slice(&number.to_le_bytes());
    out
}

/// The chain and number of either request. `body` is the message after its type byte. `None` when
/// malformed or carrying trailing bytes.
pub fn read_request(body: &[u8]) -> Option<(Chain, u32)> {
    let mut r = Reader(body);
    let chain = Chain::from_byte(r.take(1)?[0])?;
    let number = r.u32()?;
    r.0.is_empty().then_some((chain, number))
}

/// The chain (u8), number of entries (u32 LE), last height (u32 LE), the roots of the full blocks, the
/// lines past them, and then the proof to the end of the message.
pub fn proof_packet(proof: &ListProof) -> Vec<u8> {
    let mut out = Vec::with_capacity(10 + 32 * (proof.blocks.len() + proof.tail.len()) + proof.proof.len());
    out.extend_from_slice(&[PACKET_TYPE_CERT_PROOF, proof.chain.to_byte()]);
    out.extend_from_slice(&proof.len.to_le_bytes());
    out.extend_from_slice(&proof.height.to_le_bytes());
    out.extend_from_slice(proof.blocks.as_flattened());
    out.extend_from_slice(proof.tail.as_flattened());
    out.extend_from_slice(&proof.proof);
    out
}

fn take_lines(r: &mut Reader<'_>, n: usize) -> Option<Vec<Line>> {
    Some(r.take(32 * n)?.chunks_exact(32).map(|line| line.try_into().unwrap()).collect())
}

/// `body` is the message after its type byte. The proof in it is unchecked.
pub fn read_proof(body: &[u8]) -> Option<ListProof> {
    let mut r = Reader(body);
    let chain = Chain::from_byte(r.take(1)?[0])?;
    let (len, height) = (r.u32()?, r.u32()?);
    let (blocks, tail) = (len as usize / BLOCK, len as usize % BLOCK);
    if len == 0 || blocks > MAX_BLOCKS || (chain == Chain::Tfc && height != len) {
        return None;
    }
    let (blocks, tail) = (take_lines(&mut r, blocks)?, take_lines(&mut r, tail)?);
    (1..=MAX_PROOF_BYTES).contains(&r.0.len()).then(|| ListProof { chain, len, height, blocks, tail, proof: r.0.to_vec() })
}

/// The chain (u8), the number of the block (u32 LE), and its [`BLOCK`] lines.
pub fn lines_packet(chain: Chain, block: u32, lines: &[Line; BLOCK]) -> Vec<u8> {
    let mut out = vec![PACKET_TYPE_CERT_LINES, chain.to_byte()];
    out.extend_from_slice(&block.to_le_bytes());
    out.extend_from_slice(lines.as_flattened());
    out
}

/// `body` is the message after its type byte. The lines are unchecked.
pub fn read_lines(body: &[u8]) -> Option<(Chain, u32, Vec<Line>)> {
    let mut r = Reader(body);
    let chain = Chain::from_byte(r.take(1)?[0])?;
    let block = r.u32()?;
    let lines = take_lines(&mut r, BLOCK)?;
    r.0.is_empty().then_some((chain, block, lines))
}

/// The lines of the proofs this node goes by, near its own entries.
#[derive(Default)]
pub struct ProvenLines([HashSet<Line>; 2]);

impl ProvenLines {
    /// Replaces the lines of `chain`.
    pub fn set(&mut self, chain: Chain, lines: HashSet<Line>) {
        self.0[chain as usize] = lines;
    }

    pub fn contains(&self, line: &Line) -> bool {
        self.0.iter().any(|lines| lines.contains(line))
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

/// What a chain's list holds for `fat_pointer`'s certificate. `None` where no proof can cover it.
pub fn line_of(fat_pointer: &FatPointerToTFC, voting: &VotingRoster) -> Option<Line> {
    certificate_list::line(&statement_of(fat_pointer, voting)?).ok()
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
pub fn verdict(fat_pointer: &FatPointerToTFC, height: BftHeight64, voting: &VotingRoster, proven: &ProvenLines) -> Verdict {
    if !names_quorum(fat_pointer, height, voting) {
        Verdict::Invalid
    } else if fat_pointer.certificate.is_empty() || line_of(fat_pointer, voting).is_some_and(|line| proven.contains(&line)) {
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

    fn any_lines(rng: &mut StdRng, n: usize) -> Vec<Line> {
        (0..n).map(|_| rng.random()).collect()
    }

    fn any_proof(rng: &mut StdRng) -> ListProof {
        let chain = if rng.random() { Chain::Tfc } else { Chain::Pow };
        let blocks = rng.random_range(0..5);
        // Often at a block's edge.
        let tail = if rng.random_ratio(1, 4) { rng.random_range(0..2) } else { rng.random_range(0..60) };
        let tail = if blocks == 0 { tail.max(1) } else { tail };
        let len = (blocks * BLOCK + tail) as u32;
        let height = if chain == Chain::Tfc { len } else { rng.random() };
        let mut proof = vec![0; rng.random_range(1..600)];
        rng.fill_bytes(&mut proof);
        ListProof { chain, len, height, blocks: any_lines(rng, blocks), tail: any_lines(rng, tail), proof }
    }

    #[test]
    fn a_changed_proof_message_is_refused_or_reads_as_exactly_what_it_says() {
        let mut rng = seeded();
        let (mut refused, mut read_changed) = (0, 0);
        for _ in 0..50_000 {
            let sent = any_proof(&mut rng);
            let packet = proof_packet(&sent);
            assert_eq!(read_proof(&packet[1..]).as_ref(), Some(&sent));

            let mut body = packet[1..].to_vec();
            for _ in 0..rng.random_range(1..4) {
                // Half the changes fall in the header.
                let end = if rng.random() { body.len().min(9) } else { body.len() };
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
                    assert_eq!(&proof_packet(&read)[1..], &body[..]);
                    assert_eq!(read.list().len(), read.len);
                    if (&read.blocks, &read.tail) != (&sent.blocks, &sent.tail) {
                        assert_ne!(read.list().commitment(), sent.list().commitment());
                    }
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
    fn a_proven_line_vouches_for_exactly_its_own_certificate() {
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

            let mut proven = ProvenLines::default();
            let unproven = if quorum { Verdict::Undetermined } else { Verdict::Invalid };
            assert_eq!(verdict(&pointer, height, &voting, &proven), unproven);
            let statement = statement_of(&pointer, &voting);
            assert_eq!(statement.is_some(), quorum);
            let Some(statement) = statement else {
                invalid += 1;
                continue;
            };
            let line = line_of(&pointer, &voting).unwrap();
            assert_eq!(certificate_list::line(&statement), Ok(line));
            let chain = if rng.random() { Chain::Tfc } else { Chain::Pow };
            proven.set(chain, any_lines(&mut rng, 3).into_iter().chain([line]).collect());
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
}
