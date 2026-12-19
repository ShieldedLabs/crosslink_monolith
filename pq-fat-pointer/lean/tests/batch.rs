use crosslink_lean::{init, join_batch, prove, use_batch, verify};
use pq_statement::Batch;
use std::fs;

// Exercise public verification and the actual recursive guest. Only two
// signatures are needed, even in the test with unselected and padded rows.
#[test]
fn batch_certificate_and_sparse_workers() -> anyhow::Result<()> {
    use_batch()?;
    init();

    // Reuse the packed run's public inputs to check the full recursive
    // certificate without reproving all 1,024 signatures in CI.
    let mut full: pq_statement::Statement =
        bincode::deserialize(include_bytes!("vectors/packed-1024.public"))?;
    assert_eq!(full.context.seats, 1024);
    assert_eq!(full.context.bitmap, [u32::MAX; 32]);
    let root = include_bytes!("vectors/batch-1024.proof");
    verify(&full, root)?;
    full.context.bitmap[31] ^= 1 << 31;
    assert!(verify(&full, root).is_err());

    let mut b: Batch = bincode::deserialize(include_bytes!("vectors/pair.batch"))?;
    let statement = b.statement().unwrap();
    let proof = prove(&b, 0, 2, None)?;
    verify(&statement, &proof)?;
    assert!(verify(&statement, include_bytes!("vectors/packed-pair.proof")).is_err());
    let changes: &[fn(&mut pq_statement::Statement)] = &[
        |s| s.context.vote.round ^= 1,
        |s| s.context.vote.height += 1,
        |s| s.context.bitmap[0] ^= 2,
        |s| s.context.seats = 3,
        |s| s.roster[0] ^= 1,
    ];
    for change in changes {
        let mut bad = statement.clone();
        change(&mut bad);
        assert!(verify(&bad, &proof).is_err());
    }
    for i in [0, proof.len() / 2, proof.len() - 1] {
        let mut bad = proof.clone();
        bad[i] ^= 1;
        assert!(verify(&statement, &bad).is_err());
    }

    b.rows[0].stake = 5;
    b.rows[1].stake = 1;
    b.rows[1].signature = None;
    b.context.bitmap[0] = 1;
    let mut third = b.rows[1].clone();
    third.key[0] ^= 1;
    b.rows.push(third);
    b.context.seats = 3;
    let public = b.statement().unwrap();
    verify(&public, &prove(&b, 0, 4, None)?)?;
    let dir = std::env::temp_dir().join(format!("batch-workers-{}", std::process::id()));
    fs::create_dir(&dir)?;
    for start in [0, 2] {
        let proof = prove(&b, start, 2, None)?;
        fs::write(dir.join(format!("node-{start}-2")), proof)?;
    }
    let root = join_batch(&b, 0, 4, &dir, 2)?;
    verify(&public, &root)?;
    assert!(join_batch(&b, 0, 4, &dir, 3).is_err());
    fs::copy(dir.join("node-0-2"), dir.join("node-2-2"))?;
    assert!(prove(&b, 0, 4, Some(&dir)).is_err());
    fs::remove_dir_all(dir)?;
    b.rows[0].stake = 4;
    assert!(
        prove(&b, 0, 4, None)
            .unwrap_err()
            .to_string()
            .contains("insufficient stake")
    );
    Ok(())
}
