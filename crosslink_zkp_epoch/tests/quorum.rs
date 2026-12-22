//! The quorum and step circuits against honest and corrupted witnesses, from a random seed each
//! run. `QUORUM_SEED=<64 hex digits>` replays a run. Needs `circuits/*.iwk` (`./export.sh`).

use crosslink_zkp_epoch::{
    CertificateTree, Circuit, Constraints, Public, Roster, SEAT_WITNESS_BYTES, SEATS, Seat,
    Statement, Step, TREE_DEPTH,
    blincs::{self, SIG_BYTES, SigningKey},
    identity_digest, is_quorum, seat_message, step_witness, tree_leaf, tree_root, verify_chain,
    witness,
};
use std::time::Instant;

const KERNEL: &str = "circuits/quorum.iwk";
const STEP_KERNEL: &str = "circuits/step.iwk";

struct Rng(blake3::OutputReader);

impl Rng {
    fn from_env(name: &str) -> Self {
        let mut seed = [0u8; 32];
        match std::env::var("QUORUM_SEED") {
            Ok(hex) => {
                for (i, b) in seed.iter_mut().enumerate() {
                    *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
                }
            }
            Err(_) => getrandom::fill(&mut seed).unwrap(),
        }
        println!("{name}: QUORUM_SEED={}", blake3::Hash::from_bytes(seed).to_hex());
        Self(blake3::Hasher::new_keyed(&seed).finalize_xof())
    }
    fn bytes<const N: usize>(&mut self) -> [u8; N] {
        let mut out = [0u8; N];
        self.0.fill(&mut out);
        out
    }
    fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.bytes())
    }
    fn below(&mut self, n: usize) -> usize {
        (self.u64() % n as u64) as usize
    }
    fn junk(&mut self) -> Vec<u8> {
        let mut out = vec![0u8; SIG_BYTES];
        self.0.fill(&mut out);
        out
    }
}

fn pool() -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new().num_threads(8).build().unwrap()
}

/// Four keys, one identity, and every seat's honest signature over it.
struct World {
    keys: Vec<SigningKey>,
    identity: [u8; 32],
    signed: [Vec<u8>; SEATS],
}

impl World {
    fn new(rng: &mut Rng) -> Self {
        let start = Instant::now();
        let keys: Vec<_> = (0..SEATS).map(|_| SigningKey::from_seed(&rng.bytes())).collect();
        let identity = identity_digest(&rng.bytes(), &rng.bytes(), rng.u64(), rng.u64() as u32);
        let signed = std::array::from_fn(|j| {
            keys[j].sign(&seat_message(&identity, &keys[j].public()), &rng.bytes())
        });
        println!("4 keys and 4 signatures: {:.1} s", start.elapsed().as_secs_f64());
        Self { keys, identity, signed }
    }

    fn roster(&self, stakes: [u64; SEATS]) -> Roster {
        std::array::from_fn(|j| Seat { pk: self.keys[j].public(), stake: stakes[j] })
    }

    /// Fresh signatures over another identity by the seats in the bitmap, random bytes otherwise.
    fn sign(&self, identity: &[u8; 32], bitmap: u8, rng: &mut Rng) -> [Vec<u8>; SEATS] {
        std::array::from_fn(|j| {
            if bitmap >> j & 1 == 1 {
                self.keys[j].sign(&seat_message(identity, &self.keys[j].public()), &rng.bytes())
            } else {
                rng.junk()
            }
        })
    }

    /// Honest signatures for the seats in the bitmap, random bytes for the others.
    fn signatures(&self, bitmap: u8, rng: &mut Rng) -> [Vec<u8>; SEATS] {
        std::array::from_fn(|j| {
            if bitmap >> j & 1 == 1 { self.signed[j].clone() } else { rng.junk() }
        })
    }
}

fn random_stakes(rng: &mut Rng) -> [u64; SEATS] {
    std::array::from_fn(|_| match rng.below(4) {
        0 => rng.u64() | 1 << 63,
        1 => 1 + rng.below(8) as u64,
        _ => 1 + rng.u64() % (1 << 40),
    })
}

fn bitmaps(roster: &Roster, quorum: bool) -> Vec<u8> {
    (0..1u8 << SEATS).filter(|&b| is_quorum(roster, b) == quorum).collect()
}

fn pick(rng: &mut Rng, from: &[u8]) -> u8 {
    from[rng.below(from.len())]
}

/// Three certificates appended to the certificate tree, one step proof each, then every way a
/// step can lie about the tree.
#[test]
fn step_chain_appends_and_refuses_corrupted() {
    let mut rng = Rng::from_env("step");
    let rng = &mut rng;
    let world = World::new(rng);
    let constraints = Constraints::step(STEP_KERNEL).unwrap();
    let circuit = Circuit::step(STEP_KERNEL).unwrap();
    let pool = pool();
    let roster = world.roster(random_stakes(rng));

    let mut tree = CertificateTree::default();
    let mut chain = Vec::new();
    let mut last = None;
    for _ in 0..3 {
        let identity = identity_digest(&rng.bytes(), &rng.bytes(), rng.u64(), rng.u64() as u32);
        let bitmap = pick(rng, &bitmaps(&roster, true));
        let sigs = world.sign(&identity, bitmap, rng);
        let certificate = Statement::new(&roster, &identity, bitmap, &sigs);
        let (step, siblings) = tree.step(certificate);
        let private = step_witness(&siblings, &witness(&roster, &identity, &sigs));
        constraints.check(&step, &private).unwrap();
        let start = Instant::now();
        let proof = pool.install(|| circuit.prove(&step, &private)).unwrap();
        println!("step {}: bitmap {bitmap:04b}, proof {} bytes in {:.2} s",
            step.count, proof.len(), start.elapsed().as_secs_f64());
        chain.push((step, proof));
        last = Some((step, siblings, private, identity, sigs));
    }
    let start = Instant::now();
    assert_eq!(verify_chain(&circuit, &chain).unwrap(), (3, tree.root()));
    println!("chain of 3 verified in {:.3} s", start.elapsed().as_secs_f64());

    // A chain is its steps in order from the empty tree.
    let mut swapped = chain.clone();
    swapped.swap(1, 2);
    assert!(verify_chain(&circuit, &swapped).is_err(), "accepted steps out of order");
    assert!(verify_chain(&circuit, &chain[1..]).is_err(), "accepted a chain without its start");
    let mut crossed = chain.clone();
    crossed[2].1 = chain[1].1.clone();
    assert!(verify_chain(&circuit, &crossed).is_err(), "accepted another step's proof");

    // (d) The leaf was appended. The third step wrote index 2.
    let (step, siblings, private, identity, sigs) = last.unwrap();
    assert_eq!(step.count, 2);
    let refuses = |what: &str, step: &Step, private: &[u8]| {
        assert!(constraints.check(step, private).is_err(), "accepted: {what}");
    };
    for _ in 0..4 {
        let mut bad = private.clone();
        bad[rng.below(32 * TREE_DEPTH)] ^= 1 << rng.below(8);
        refuses("an altered sibling", &step, &bad);
    }
    for count in [1, 3, 0, 2 | 1 << (32 + rng.below(32))] {
        refuses(&format!("count {count}"), &Step { count, ..step }, &private);
    }
    let mut after = step.after;
    after[rng.below(32)] ^= 1 << rng.below(8);
    refuses("another root after", &Step { after, ..step }, &private);
    let mut before = step.before;
    before[rng.below(32)] ^= 1 << rng.below(8);
    refuses("another root before", &Step { before, ..step }, &private);
    let mut words = step.words();
    assert_eq!(words.len(), 24);
    words[23] = 1 << rng.below(64);
    assert!(constraints.check(&words, &private).is_err(), "accepted a reserved word in use");

    // A leaf that is not this certificate's: the prover builds the tree it wants.
    let leaf = tree_leaf(&step.certificate.commitment, &step.certificate.roster);
    assert_eq!(tree_root(&leaf, 2, &siblings), step.after);
    let other: [u8; 32] = rng.bytes();
    refuses("a leaf that is not the certificate's",
        &Step { after: tree_root(&other, 2, &siblings), ..step }, &private);
    // Writing over the leaf at index 1: its path opens to the root before, but not from zero.
    let mut earlier = CertificateTree::default();
    earlier.append(&tree_leaf(&chain[0].0.certificate.commitment, &chain[0].0.certificate.roster));
    let path = earlier.siblings();
    let over = Step { count: 1, after: tree_root(&leaf, 1, &path), ..step };
    refuses("a write over an earlier leaf",
        &over, &step_witness(&path, &witness(&roster, &identity, &sigs)));
    // The quorum statements hold in the step circuit as well.
    let short = pick(rng, &bitmaps(&roster, false));
    let short_sigs = world.sign(&identity, short, rng);
    let mut again = CertificateTree::default();
    let (short_step, short_siblings) =
        again.step(Statement::new(&roster, &identity, short, &short_sigs));
    refuses("a step without a quorum", &short_step,
        &step_witness(&short_siblings, &witness(&roster, &identity, &short_sigs)));
}

#[test]
fn blincs_matches_the_reference_vectors() {
    let path = "../../epoch_measure/blincs-paper/blincs_v2_kat.json";
    let text = std::fs::read_to_string(path).expect("blincs-paper checkout (see prepare.sh)");
    let kat: serde_json::Value = serde_json::from_str(&text).unwrap();
    let hex = |v: &serde_json::Value| -> Vec<u8> {
        let s = v.as_str().unwrap();
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
    };
    let key = SigningKey::from_seed(&hex(&kat["keypair_seed"]).try_into().unwrap());
    let pk = key.public();
    assert_eq!(pk.to_vec(), hex(&kat["pk"]));
    let w = &kat["wots_mt_kat"];
    let digest: [u8; 16] = hex(&w["digest16"]).try_into().unwrap();
    let digits = blincs::digits_of(&digest);
    let expected: Vec<u64> = w["digits"].as_array().unwrap().iter().map(|d| d.as_u64().unwrap()).collect();
    assert_eq!(digits.map(u64::from).to_vec(), expected);
    for vector in kat["vectors"].as_array().unwrap() {
        let msg = hex(&vector["msg_hex"]);
        let sig = hex(&vector["sig_hex"]);
        assert_eq!(key.sign(&msg, &hex(&vector["opt_rand"]).try_into().unwrap()), sig);
        assert!(blincs::verify(&pk, &msg, &sig));
        let mut rng = Rng::from_env("reference vector");
        for _ in 0..40 {
            let mut bad = sig.clone();
            bad[rng.below(SIG_BYTES)] ^= 1 << rng.below(8);
            assert!(!blincs::verify(&pk, &msg, &bad));
        }
        let mut other = msg.clone();
        other.push(0);
        assert!(!blincs::verify(&pk, &other, &sig));
    }
}

#[test]
fn digits_round_trip() {
    let mut rng = Rng::from_env("digits");
    for _ in 0..20_000 {
        let digest: [u8; 16] = rng.bytes();
        let digits = blincs::digits_of(&digest);
        assert_eq!(digits.iter().map(|&d| u32::from(d)).sum::<u32>(), 89);
        assert_eq!(blincs::digest_of(&digits), Some(digest));
        // Changing one digit breaks the bucket sizes; swapping two changes the digest.
        let (i, j) = (rng.below(64), rng.below(64));
        let mut swapped = digits;
        swapped.swap(i, j);
        if digits[i] != digits[j] {
            assert_ne!(blincs::digest_of(&swapped), Some(digest));
            let mut changed = digits;
            changed[i] = digits[j];
            assert_eq!(blincs::digest_of(&changed), None);
        }
    }
}

/// Timings for the README: `cargo test --release --test quorum -- --ignored --nocapture measure`.
#[test]
#[ignore]
fn measure() {
    let mut rng = Rng::from_env("measure");
    let rng = &mut rng;
    let world = World::new(rng);
    let circuit = Circuit::quorum(KERNEL).unwrap();
    let roster = world.roster([5, 6, 7, 8]);
    let sigs = world.signatures(0b1111, rng);
    let statement = Statement::new(&roster, &world.identity, 0b1111, &sigs);
    let start = Instant::now();
    let private = witness(&roster, &world.identity, &sigs);
    println!("witness bytes {} in {:.4} s", private.len(), start.elapsed().as_secs_f64());
    for workers in [8, 4, 1] {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(workers).build().unwrap();
        let mut prove = Vec::new();
        let mut verify = Vec::new();
        let mut size = 0;
        for _ in 0..if workers == 1 { 2 } else { 4 } {
            let start = Instant::now();
            let proof = pool.install(|| circuit.prove(&statement, &private)).unwrap();
            prove.push(start.elapsed().as_secs_f64());
            size = proof.len();
            let start = Instant::now();
            pool.install(|| circuit.verify(&statement, &proof)).unwrap();
            verify.push(start.elapsed().as_secs_f64());
        }
        println!("workers {workers}: proof {size} bytes, prove {prove:.2?} s, verify {verify:.3?} s");
    }
}

#[test]
fn quorum_circuit_accepts_honest_and_refuses_corrupted() {
    let mut rng = Rng::from_env("quorum");
    let rng = &mut rng;
    let world = World::new(rng);
    let start = Instant::now();
    let constraints = Constraints::quorum(KERNEL).unwrap();
    let circuit = Circuit::quorum(KERNEL).unwrap();
    println!("circuit loaded twice: {:.1} s", start.elapsed().as_secs_f64());
    let pool = pool();

    let accepts = |roster: &Roster, statement: &Statement, sigs: &[Vec<u8>; SEATS]| {
        constraints.check(statement, &witness(roster, &world.identity, sigs))
    };
    let refuses = |what: &str, roster: &Roster, statement: &Statement, sigs: &[Vec<u8>; SEATS]| {
        assert!(accepts(roster, statement, sigs).is_err(), "accepted: {what}");
    };

    // Honest: a random roster and a random quorum of it.
    let roster = world.roster(random_stakes(rng));
    let bitmap = pick(rng, &bitmaps(&roster, true));
    let sigs = world.signatures(bitmap, rng);
    let statement = Statement::new(&roster, &world.identity, bitmap, &sigs);
    let honest = witness(&roster, &world.identity, &sigs);
    assert_eq!(honest.len(), SEATS * SEAT_WITNESS_BYTES);
    let start = Instant::now();
    constraints.check(&statement, &honest).unwrap();
    println!("stakes {:?} bitmap {bitmap:04b}; one constraint check: {:.2} s",
        roster.map(|s| s.stake), start.elapsed().as_secs_f64());
    let start = Instant::now();
    let proof = pool.install(|| circuit.prove(&statement, &honest)).unwrap();
    let proved = start.elapsed().as_secs_f64();
    let start = Instant::now();
    pool.install(|| circuit.verify(&statement, &proof)).unwrap();
    println!("proof {} bytes, proved in {proved:.2} s, verified in {:.3} s",
        proof.len(), start.elapsed().as_secs_f64());

    // The proof holds for its own statement only.
    let flip = |bytes: &mut [u8; 32], rng: &mut Rng| bytes[rng.below(32)] ^= 1 << rng.below(8);
    let mut other = statement;
    flip(&mut other.roster, rng);
    assert!(circuit.verify(&other, &proof).is_err(), "accepted another roster");
    let mut other = statement;
    flip(&mut other.identity, rng);
    assert!(circuit.verify(&other, &proof).is_err(), "accepted another identity");
    let mut other = statement;
    flip(&mut other.commitment, rng);
    assert!(circuit.verify(&other, &proof).is_err(), "accepted another commitment");
    for b in (0..1u8 << SEATS).filter(|&b| b != bitmap) {
        let other = Statement { bitmap: b, ..statement };
        assert!(circuit.verify(&other, &proof).is_err(), "accepted bitmap {b:04b}");
    }
    for _ in 0..3 {
        let mut bad = proof.clone();
        bad[rng.below(proof.len())] ^= 1 << rng.below(8);
        assert!(circuit.verify(&statement, &bad).is_err(), "accepted an altered proof");
    }

    // Any single flip of the private input is refused. The signature bytes of a seat outside the
    // bitmap are the exception: nothing is stated about them, and the top layer's are free.
    let mut flips = 0;
    while flips < 16 {
        let mut bad = honest.clone();
        let at = rng.below(bad.len());
        let (seat, within) = (at / SEAT_WITNESS_BYTES, at % SEAT_WITNESS_BYTES);
        if bitmap >> seat & 1 == 0 && (56..56 + SIG_BYTES).contains(&within) {
            continue;
        }
        flips += 1;
        bad[at] ^= 1 << rng.below(8);
        assert!(constraints.check(&statement, &bad).is_err(), "accepted a flip at byte {at}");
    }
    // Bytes of a seat outside the bitmap are not committed: others do as well.
    if bitmap != 0b1111 {
        let again = world.signatures(bitmap, rng);
        accepts(&roster, &statement, &again).unwrap();
    }

    // (a) Quorum by stake.
    let short = pick(rng, &bitmaps(&roster, false));
    let short_sigs = world.signatures(short, rng);
    refuses("a bitmap without a quorum", &roster,
        &Statement::new(&roster, &world.identity, short, &short_sigs), &short_sigs);
    let mut richer = roster;
    let seat = (0..SEATS).find(|j| bitmap >> j & 1 == 1).unwrap();
    richer[seat].stake = richer[seat].stake.wrapping_add(1 + rng.u64() % 1000);
    refuses("a stake the roster does not hold", &richer, &statement, &sigs);
    let a = 1 + rng.u64() % (1 << 62);
    let thirds = world.roster([a, a, a, 0]);
    for (b, quorum) in [(0b0011u8, false), (0b0111, true), (0b0101, false)] {
        let s = world.signatures(b, rng);
        let st = Statement::new(&thirds, &world.identity, b, &s);
        assert_eq!(accepts(&thirds, &st, &s).is_ok(), quorum, "stake {a} x3, bitmap {b:04b}");
    }
    let full = world.roster([u64::MAX; SEATS]);
    for (b, quorum) in [(0b1110u8, true), (0b1010, false)] {
        let s = world.signatures(b, rng);
        let st = Statement::new(&full, &world.identity, b, &s);
        assert_eq!(accepts(&full, &st, &s).is_ok(), quorum, "full stakes, bitmap {b:04b}");
    }

    // (b) The bitmap is exactly the seats checked.
    let all = world.signatures(0b1111, rng);
    let even = world.roster([7, 7, 7, 7]);
    let victim = rng.below(SEATS);
    let mut forged = all.clone();
    forged[victim] = rng.junk();
    let forged_statement = Statement::new(&even, &world.identity, 0b1111, &forged);
    refuses("a counted seat without a signature", &even, &forged_statement, &forged);
    let mut idle = even;
    idle[victim].stake = 0;
    refuses("a counted seat without stake", &idle,
        &Statement::new(&idle, &world.identity, 0b1111, &all), &all);
    let elsewhere = identity_digest(&rng.bytes(), &rng.bytes(), rng.u64(), 0);
    let mut stale = all.clone();
    stale[victim] = world.keys[victim]
        .sign(&seat_message(&elsewhere, &world.keys[victim].public()), &rng.bytes());
    refuses("a signature over another identity", &even,
        &Statement::new(&even, &world.identity, 0b1111, &stale), &stale);
    let wide = 0b1111 | 1 << (4 + rng.below(4));
    refuses("a bitmap naming a seat past the roster", &even,
        &Statement::new(&even, &world.identity, wide, &all), &all);
    let mut swapped = all.clone();
    swapped.swap(victim, (victim + 1) % SEATS);
    refuses("signatures under the wrong seats", &even,
        &Statement::new(&even, &world.identity, 0b1111, &swapped), &swapped);

    // (c) The signatures hash to the commitment.
    let even_statement = Statement::new(&even, &world.identity, 0b1111, &all);
    accepts(&even, &even_statement, &all).unwrap();
    let regions = [(0, 32), (32, 3072), (3104, 1024), (4128, 128), (4256, 1024), (5280, 128),
        (5408, 1024), (6432, 224)];
    for (start, len) in regions {
        let mut bent = all.clone();
        let at = start + rng.below(len);
        bent[victim][at] ^= 1 << rng.below(8);
        // The prover recomputes hints and commitment for the altered bytes, and still fails.
        refuses(&format!("signature byte {at} altered"), &even,
            &Statement::new(&even, &world.identity, 0b1111, &bent), &bent);
        refuses(&format!("signature byte {at} differs from the commitment"), &even,
            &even_statement, &bent);
    }
    let mut resigned = all.clone();
    resigned[victim] = world.keys[victim]
        .sign(&seat_message(&world.identity, &world.keys[victim].public()), &rng.bytes());
    assert_ne!(resigned[victim], all[victim]);
    accepts(&even, &Statement::new(&even, &world.identity, 0b1111, &resigned), &resigned).unwrap();
    refuses("a valid signature that is not the committed one", &even, &even_statement, &resigned);

    // A prover that runs anyway on a refused witness gets no proof that verifies.
    let bad = witness(&even, &world.identity, &forged);
    match pool.install(|| circuit.prove(&forged_statement, &bad)) {
        Ok(proof) => assert!(circuit.verify(&forged_statement, &proof).is_err(),
            "a proof of a forged seat verified"),
        Err(e) => println!("prover refused the forged seat: {e}"),
    }
}
