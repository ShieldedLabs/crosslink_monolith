//! Upstream's published vectors, made again byte for byte; vectors for the vote shape; and random
//! keys, messages and damage. `SEED` replays a run, `ROUNDS` sets its length, and `CASES` names a
//! file to receive the cases, which `reference/oracle.py` checks with upstream's Python.
//! Run in release: the published shapes hash 400 million times.

use reference::{Fixture, Shape, SigningKey, VOTE_SHAPE};
use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::io::Write;

type Vector = HashMap<String, Vec<u8>>;

/// One object to a line, whose values are strings.
fn parse(json: &str) -> Vec<Vector> {
    (json.lines().filter(|line| line.contains(':')))
        .map(|line| {
            let strings: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
            (strings.chunks(2))
                .map(|pair| (pair[0].into(), unhex(pair[1]).unwrap_or_default()))
                .collect()
        })
        .collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok())
        .collect()
}

fn array<const N: usize>(bytes: &[u8]) -> [u8; N] {
    bytes.try_into().unwrap()
}

fn check(vectors: &str) -> usize {
    let vectors = parse(vectors);
    for v in &vectors {
        let shape = Shape::from_bytes(array(&v["shape4"])).unwrap();
        let key = SigningKey::from_seed(&array(&v["seed"]), shape);
        assert_eq!(key.public()[..], v["vk"]);
        let sig = key.sign(&v["ctx"], &v["msg"], &array(&v["opt_rand"]));
        assert_eq!(sig, v["sig"]);
        assert!(reference::verify(&key.public(), &v["ctx"], &v["msg"], &sig));
        if shape.heights() == VOTE_SHAPE && v["ctx"] == pq_blincs::CONTEXT {
            let msg = array(&v["msg"]);
            assert!(pq_blincs::verify(&key.public(), &msg, &array(&sig)));
        }
    }
    vectors.len()
}

#[test]
fn upstream_vectors() {
    // blincs_opt3_designx_kat.json of servil-software-factory/blincs at 226c9583.
    assert_eq!(check(include_str!("upstream.json")), 6);
}

#[test]
fn vote_vectors() {
    assert_eq!(check(include_str!("vote.json")), 3);
}

struct Rng(blake3::OutputReader);

impl Rng {
    fn bytes(&mut self, len: usize) -> Vec<u8> {
        let mut out = vec![0; len];
        self.0.fill(&mut out);
        out
    }

    fn below(&mut self, n: usize) -> usize {
        (u64::from_le_bytes(array(&self.bytes(8))) % n as u64) as usize
    }

    fn some_bytes(&mut self, max: usize) -> Vec<u8> {
        let len = self.below(max + 1);
        self.bytes(len)
    }

    fn flip(&mut self, bytes: &mut [u8]) {
        let bit = self.below(8 * bytes.len());
        bytes[bit / 8] ^= 1 << (bit % 8);
    }
}

fn setting(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn random_signatures_and_damage() {
    let seed = setting("SEED").unwrap_or_else(|| RandomState::new().hash_one(0));
    eprintln!("SEED={seed}");
    let mut rng = Rng(blake3::Hasher::new()
        .update(&seed.to_le_bytes())
        .finalize_xof());
    let mut file = std::env::var("CASES")
        .ok()
        .map(|path| std::fs::File::create(path).unwrap());
    let mut judge = |vk: &[u8], ctx: &[u8], msg: &[u8], sig: &[u8], valid: bool| {
        assert_eq!(reference::verify(&array(vk), ctx, msg, sig), valid);
        if let (Ok(msg), Ok(sig), true) =
            (msg.try_into(), sig.try_into(), ctx == pq_blincs::CONTEXT)
        {
            assert_eq!(pq_blincs::verify(&array(vk), msg, sig), valid);
        }
        if let Some(file) = &mut file {
            let [vk, ctx, msg, sig] = [vk, ctx, msg, sig].map(hex);
            let valid = u8::from(valid);
            writeln!(file, "{valid} vk={vk} ctx={ctx} msg={msg} sig={sig}").unwrap();
        }
    };
    for _ in 0..setting("ROUNDS").unwrap_or(200) {
        let seed = array(&rng.bytes(32));
        let vote = rng.below(3) > 0;
        let (ctx, msg) = match rng.below(4) {
            0 => {
                let longest = [200, 3000][rng.below(2)];
                (rng.some_bytes(255), rng.some_bytes(longest))
            }
            _ => (pq_blincs::CONTEXT.to_vec(), rng.bytes(32)),
        };
        let (vk, sig) = if vote {
            let key = Fixture::new(&seed);
            (key.public(), key.sign(&ctx, &msg))
        } else {
            let shape = loop {
                let layers = 1 + rng.below(4);
                let heights: Vec<u8> = (0..layers).map(|_| 1 + rng.below(8) as u8).collect();
                if let Some(shape) = Shape::new(&heights) {
                    break shape;
                }
            };
            let key = SigningKey::from_seed(&seed, shape);
            (key.public(), key.sign(&ctx, &msg, &array(&rng.bytes(32))))
        };
        judge(&vk, &ctx, &msg, &sig, true);

        let (mut vk, mut ctx, mut msg, mut sig) = (vk.to_vec(), ctx, msg, sig);
        match rng.below(8) {
            0 => rng.flip(&mut vk),
            1 if !ctx.is_empty() => rng.flip(&mut ctx),
            2 if !msg.is_empty() => rng.flip(&mut msg),
            3 => sig.truncate(rng.below(sig.len())),
            4 => rng.flip(&mut sig[..68]),
            5 => sig[..68].rotate_left(4),
            6 if !msg.is_empty() && ctx.len() < 255 => ctx.push(msg.remove(0)),
            _ => rng.flip(&mut sig),
        }
        judge(&vk, &ctx, &msg, &sig, false);
    }
}
