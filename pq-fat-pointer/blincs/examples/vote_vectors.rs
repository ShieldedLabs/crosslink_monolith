//! Writes `tests/vote.json` to the path given, and prints how long keys and signatures take.

use reference::{Shape, SigningKey, VOTE_SHAPE};
use std::time::Instant;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn main() {
    let path = std::env::args().nth(1).expect("the file to write");
    let shape = Shape::new(&VOTE_SHAPE).unwrap();
    let seed = std::array::from_fn(|i| i as u8);
    let start = Instant::now();
    let key = SigningKey::from_seed(&seed, shape);
    println!("key {:?}", start.elapsed());

    let vote: [u8; 32] = std::array::from_fn(|i| 0x80 + i as u8);
    let long: Vec<u8> = (0..2000).map(|i| (i % 251) as u8).collect();
    let cases: [(&str, &[u8], &[u8], u8); 3] = [
        ("vote", pq_blincs::CONTEXT, &vote, 0x77),
        ("empty", b"", b"", 0),
        ("long", &long[..255], &long, 0xff),
    ];
    let lines = cases.map(|(name, ctx, msg, salt)| {
        let opt_rand = [salt; 32];
        let sig = key.sign(ctx, msg, &opt_rand);
        [
            ("name", name.into()),
            ("shape4", hex(&shape.to_bytes())),
            ("seed", hex(&seed)),
            ("opt_rand", hex(&opt_rand)),
            ("ctx", hex(ctx)),
            ("msg", hex(msg)),
            ("vk", hex(&key.public())),
            ("sig", hex(&sig)),
        ]
        .map(|(name, value)| format!("\"{name}\":\"{value}\""))
        .join(",")
    });
    std::fs::write(path, format!("[\n  {{{}}}\n]\n", lines.join("},\n  {"))).unwrap();

    let start = Instant::now();
    let sigs: Vec<_> = (0..20u8)
        .map(|i| key.sign(pq_blincs::CONTEXT, &[i; 32], &[i; 32]))
        .collect();
    println!("signature {:?}", start.elapsed() / 20);
    let start = Instant::now();
    for (i, sig) in sigs.iter().enumerate() {
        let sig = sig[..].try_into().unwrap();
        assert!(pq_blincs::verify(&key.public(), &[i as u8; 32], sig));
    }
    println!("check {:?}", start.elapsed() / 20);
}
