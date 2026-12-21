//! The experimental guest uses its own bytecode, signature and roster hash.
use pq_statement::{Batch, Statement};
use std::path::Path;
use std::process::Command;

fn cli(args: &[&str]) -> bool {
    Command::new(env!("CARGO_BIN_EXE_crosslink-lean"))
        .arg("keccak")
        .args(args)
        .status()
        .unwrap()
        .success()
}

#[test]
fn check_keccak_benchmark() {
    let proof = "tests/vectors/keccak-1024.proof";
    let public = "tests/vectors/keccak-1024.public";
    assert!(cli(&["verify", public, proof]));
    assert!(cli(&[
        "execute",
        "tests/vectors/keccak-2.batch",
        "2",
        "2",
        "4",
        "unused"
    ]));
    let original = std::fs::read(public).unwrap();
    let s: Statement = bincode::deserialize(&original).unwrap();
    assert_eq!(s.context.seats, 1024);
    assert!(s.context.bitmap.iter().all(|&x| x == u32::MAX));
    // Rejection by the normal BLINCS verifier proves domain separation in this test.
    assert!(crosslink_lean::verify(&s, &std::fs::read(proof).unwrap()).is_err());
    let path = std::env::temp_dir().join(format!("keccak-test-{}", std::process::id()));
    std::fs::create_dir(&path).unwrap();
    let file = path.join("changed");
    let persist = |bytes: &[u8]| std::fs::write(Path::new(&file), bytes).unwrap();
    let changes: &[fn(&mut Statement)] = &[
        |p| p.context.bitmap[13] ^= 1,
        |p| p.roster[17] ^= 1,
        |p| p.context.vote.tfc_hash[11] ^= 1,
    ];
    for change in changes {
        let mut new = s.clone();
        change(&mut new);
        persist(&bincode::serialize(&new).unwrap());
        assert!(!cli(&["verify", file.to_str().unwrap(), proof]));
    }
    let mut batch: Batch = bincode::deserialize(include_bytes!("vectors/keccak-2.batch")).unwrap();
    batch.rows[1].signature.as_mut().unwrap()[3001] ^= 1;
    persist(&bincode::serialize(&batch).unwrap());
    assert!(!cli(&[
        "execute",
        file.to_str().unwrap(),
        "2",
        "2",
        "4",
        "unused"
    ]));
    std::fs::remove_file(file).unwrap();
    std::fs::remove_dir(path).unwrap();
}
