use std::{eprintln, string::String, vec::Vec};

use pq_blincs::FixtureKey;
use pq_statement::compact::{self as prover, Batch, Seat};
use pq_statement::Context;
use rand::{rngs::StdRng, RngExt, SeedableRng};

use super::*;
use crate::bft::scheme::{blincs_vote_message, TaggedSignature};
use crate::bft::{BftHeight64, Certificate, PubKeyID, TFCHash, Vote, CERTIFICATE_SEATS};

/// A key whose signatures verify, made in milliseconds where a hot key takes seconds.
/// `scheme::tests` holds a hot key's votes to the prover's verifier.
struct Key(FixtureKey);

impl Key {
    fn new(seed: [u8; 32]) -> Key {
        Key(FixtureKey::new(seed))
    }

    fn public_key(&self) -> PublicKey {
        PublicKey::Blincs(self.0.public())
    }

    fn sign(&self, signed_vote: &[u8; 108]) -> TaggedSignature {
        TaggedSignature::from(&Signature::Blincs(std::boxed::Box::new(self.0.sign(&blincs_vote_message(signed_vote)))))
    }
}

struct Case<'a> {
    vote: Vote,
    namespace: VoteNamespace,
    identities: Vec<PubKeyID>,
    keys: Vec<&'a Key>,
    stakes: Vec<u64>,
    signers: Vec<usize>,
}

impl Case<'_> {
    /// The certificate the signers make.
    fn pointer(&self) -> FatPointerToTFC {
        let certificate = Certificate::from_signers(self.signers.iter().map(|&seat| {
            // A signer past the roster signs as some member.
            let member = seat % self.keys.len();
            let key = self.keys[member];
            let vote = Vote { validator_address: self.identities[member], ..self.vote.clone() };
            let signed_bytes = self.namespace.signed_vote_bytes(&vote.to_bytes());
            (seat, key.sign(&signed_bytes))
        }))
        .unwrap();
        let mut pointer = FatPointerToTFC::from_parts(self.vote.value, self.vote.height, self.vote.round as u32, certificate);
        pointer.vote_for_block_without_finalizer_public_key.copy_from_slice(&self.vote.to_bytes()[32..]);
        pointer
    }

    fn roster<'k>(&self, public_keys: &'k [PublicKey]) -> Vec<(PubKeyID, &'k PublicKey, u64)> {
        (0..public_keys.len()).map(|seat| (self.identities[seat], &public_keys[seat], self.stakes[seat])).collect()
    }
}

/// The prover's own `Batch` of `pointer`, built field by field.
fn reference_batch(case: &Case, pointer: &FatPointerToTFC) -> Batch {
    let mut bitmap = [0u32; 32];
    for &seat in &case.signers {
        bitmap[seat / 32] |= 1 << (seat % 32);
    }
    let rows = case.keys.iter().zip(&case.stakes).enumerate().map(|(seat, (key, &stake))| Seat {
        key: key.public_key().to_bytes()[1..].to_vec(),
        stake,
        finalizer: case.identities[seat].0,
        signature: pointer.certificate.iter().find(|(position, _)| *position == seat).map(|(_, signature)| signature.as_bytes()[1..].to_vec()),
    });
    Batch {
        context: Context {
            vote: pq_statement::Vote {
                namespace: case.namespace.0,
                tfc_hash: case.vote.value.0,
                height: case.vote.height.0,
                round: case.vote.round as u32 | if case.vote.typ { pq_statement::PRECOMMIT } else { 0 },
            },
            seats: case.keys.len() as u16,
            bitmap,
        },
        rows: rows.collect(),
    }
}

/// Random rosters and quorums against the prover's own reference reader and checker: both take the
/// same certificates, make the same statement of each, and the reference finds the signatures that
/// this crate's votes carry valid, and one with a bit changed invalid.
#[test]
fn fuzz_a_certificate_reads_in_the_prover_as_what_this_crate_says_it_is() {
    let seed: u64 = rand::random();
    eprintln!("seed {seed}");
    let mut rng = StdRng::seed_from_u64(seed);

    // The first two leave a certificate that a proof can cover, and the next two a signature that
    // is invalid in one.
    const FAULTS: [&str; 10] = [
        "none", "one key twice", "signature", "another member's signature",
        "genesis", "prevote", "stake of zero", "one identity twice", "no quorum", "signer past the roster",
    ];
    let pool: Vec<Key> = (0..24).map(|_| Key::new(rng.random())).collect();
    let mut seen = [0u32; FAULTS.len()];
    while seen.iter().any(|&count| count < 12) {
        let fault = rng.random_range(0..FAULTS.len());
        let seats = rng.random_range(1..=pool.len());
        let mut keys: Vec<&Key> =pool.iter().collect();
        for i in 0..seats {
            keys.swap(i, rng.random_range(i..pool.len()));
        }
        keys.truncate(seats);
        let magnitude = rng.random_range(0..64u32);
        let stakes: Vec<u64> = (0..seats).map(|_| (rng.random::<u64>() >> magnitude).max(1)).collect();
        let mut order: Vec<usize> = (0..seats).collect();
        for i in 0..seats {
            order.swap(i, rng.random_range(i..seats));
        }
        let total: u128 = stakes.iter().map(|&stake| u128::from(stake)).sum();
        let signed = |signers: &[usize]| signers.iter().map(|&seat| u128::from(stakes[seat])).sum::<u128>();
        let quorum = (1..=seats).find(|&n| 3 * signed(&order[..n]) > 2 * total).unwrap();
        let mut signers = order[..rng.random_range(quorum..=seats)].to_vec();
        signers.sort_unstable();

        let mut case = Case {
            vote: Vote {
                validator_address: PubKeyID([0; 32]),
                value: TFCHash(rng.random()),
                height: BftHeight64((rng.random::<u64>() >> rng.random_range(0..64)).max(1)),
                typ: true,
                round: (rng.random::<u32>() >> rng.random_range(1..32)) as i32,
            },
            namespace: VoteNamespace(if rng.random() { rng.random() } else { [0; 32] }),
            identities: (0..seats).map(|_| PubKeyID(rng.random())).collect(),
            keys,
            stakes: stakes.clone(),
            signers,
        };
        let mut shared = None;
        match FAULTS[fault] {
            "genesis" => case.vote.height = BftHeight64(0),
            "prevote" => case.vote.typ = false,
            "stake of zero" => case.stakes[rng.random_range(0..seats)] = 0,
            "one key twice" | "one identity twice" | "another member's signature" if seats == 1 => continue,
            fault @ ("one key twice" | "one identity twice" | "another member's signature") => {
                let from = rng.random_range(0..seats);
                let to = (from + rng.random_range(1..seats)) % seats;
                if fault == "one identity twice" {
                    case.identities[to] = case.identities[from];
                } else {
                    case.keys[to] = case.keys[from];
                }
                shared = Some((from, to));
            }
            // The signer that makes the quorum is left out.
            "no quorum" => {
                case.signers = order[..quorum - 1].to_vec();
                case.signers.sort_unstable();
            }
            "signer past the roster" => case.signers.push(rng.random_range(seats..CERTIFICATE_SEATS)),
            _ => {}
        }

        let mut pointer = case.pointer();
        if FAULTS[fault] == "another member's signature" {
            // Two members share a hot key, and one's vote stands in the other's seat.
            let (from, to) = shared.unwrap();
            let Some(at) = case.signers.iter().position(|&seat| seat == to) else { continue };
            let vote = Vote { validator_address: case.identities[from], ..case.vote.clone() };
            let signed_bytes = case.namespace.signed_vote_bytes(&vote.to_bytes());
            let mut signatures = pointer.certificate.signatures().to_vec();
            signatures[at] = case.keys[from].sign(&signed_bytes);
            pointer.certificate = Certificate::from_parts(*pointer.certificate.signer_bitmap(), signatures).unwrap();
        }
        if FAULTS[fault] == "signature" {
            let mut signatures = pointer.certificate.signatures().to_vec();
            let one = rng.random_range(0..signatures.len());
            let mut bytes = signatures[one].as_bytes().to_vec();
            let at = rng.random_range(1..bytes.len());
            bytes[at] ^= 1 << rng.random_range(0..8);
            signatures[one] = TaggedSignature::from_bytes(&bytes).unwrap();
            pointer.certificate = Certificate::from_parts(*pointer.certificate.signer_bitmap(), signatures).unwrap();
        }

        let public_keys: Vec<PublicKey> = case.keys.iter().map(|key| key.public_key()).collect();
        let roster = case.roster(&public_keys);
        let ours = statement(
            &pointer.vote_for_block_without_finalizer_public_key,
            pointer.certificate.signer_bitmap(),
            &case.namespace,
            &roster,
        );
        let input = prover_input(&pointer, &case.namespace, &roster);
        let reference = reference_batch(&case, &pointer);
        let context: String = std::format!("{} with {seats} seats", FAULTS[fault]);
        assert_eq!(ours, reference.statement().ok().map(|statement| prover::encode(&statement)), "{context}");
        assert_eq!(ours.is_some(), fault < 4, "{context}");
        assert_eq!(input.is_some(), ours.is_some(), "{context}");
        if let Some(input) = input {
            let read = Batch::parse(&input).unwrap();
            assert_eq!(read, reference, "{context}");
            assert_eq!(read.check().is_ok(), fault < 2, "{context}");
        }
        seen[fault] += 1;
    }
    for (fault, count) in FAULTS.iter().zip(seen) {
        eprintln!("{count} cases: {fault}");
    }

    // The `certificate` example of pq-fat-pointer/recursion-vm takes this file, so that a proof can be
    // made of a certificate as large as a network's.
    if let Some(path) = std::env::var_os("CROSSLINK_PROVER_INPUT") {
        let secrets: Vec<Key> = (0..100).map(|_| Key::new(rng.random())).collect();
        let case = Case {
            vote: Vote {
                validator_address: PubKeyID([0; 32]),
                value: TFCHash(rng.random()),
                height: BftHeight64(1000),
                typ: true,
                round: 0,
            },
            namespace: VoteNamespace::NIL,
            identities: (0..secrets.len()).map(|_| PubKeyID(rng.random())).collect(),
            stakes: std::vec![100_000_000_000; secrets.len()],
            signers: (0..67).collect(),
            keys: secrets.iter().collect(),
        };
        let public_keys: Vec<PublicKey> = case.keys.iter().map(|key| key.public_key()).collect();
        let roster = case.roster(&public_keys);
        let pointer = case.pointer();
        let statement = statement(
            &pointer.vote_for_block_without_finalizer_public_key,
            pointer.certificate.signer_bitmap(),
            &case.namespace,
            &roster,
        );
        let path = std::path::PathBuf::from(path);
        std::fs::write(path.with_extension("expected"), statement.unwrap()).unwrap();
        std::fs::write(&path, prover_input(&pointer, &case.namespace, &roster).unwrap()).unwrap();
    }
}
