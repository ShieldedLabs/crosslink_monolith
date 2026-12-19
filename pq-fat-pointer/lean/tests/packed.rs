use crosslink_lean::{prove, use_packed, verify};
use pq_statement::Batch;
use std::sync::Once;

fn init() {
    static START: Once = Once::new();
    START.call_once(|| {
        use_packed().unwrap();
        crosslink_lean::init();
    });
}

fn pair() -> Batch {
    bincode::deserialize(include_bytes!("vectors/pair.batch")).unwrap()
}

#[test]
fn packed_certificate_binds_public_statement() {
    init();
    let public = pair().statement().unwrap();
    let proof = include_bytes!("vectors/packed-pair.proof");
    verify(&public, proof).unwrap();
    assert!(verify(&public, include_bytes!("vectors/pair.proof")).is_err());
    let mutations: &[fn(&mut pq_statement::Statement)] = &[
        |s| s.context.vote.height += 1,
        |s| s.context.vote.round ^= 1,
        |s| s.context.bitmap[0] = 1,
        |s| s.context.seats = 3,
        |s| s.roster[2] ^= 1,
    ];
    for mutate in mutations {
        let mut changed = public.clone();
        mutate(&mut changed);
        assert!(verify(&changed, proof).is_err());
    }
    for i in [0, proof.len() / 2, proof.len() - 1] {
        let mut changed = proof.to_vec();
        changed[i] ^= 1;
        assert!(verify(&public, &changed).is_err());
    }
    assert!(verify(&public, &proof[..proof.len() - 1]).is_err());
}

#[test]
#[ignore = "generates sparse recursive tree and checks worker proof reuse"]
fn sparse_workers() -> anyhow::Result<()> {
    use std::fs;
    init();
    let mut batch = pair();
    batch.rows[0].stake = 5;
    batch.rows[1].signature = None;
    batch.context.bitmap[0] = 1;
    let mut unsigned = batch.rows[1].clone();
    unsigned.key[0] ^= 1;
    batch.rows.push(unsigned);
    batch.context.seats = 3;
    let dir = std::env::temp_dir().join(format!("packed-workers-{}", std::process::id()));
    fs::create_dir(&dir)?;
    for i in [0, 2] {
        let proof = prove(&batch, i, 2, None)?;
        fs::write(dir.join(format!("node-{i}-2")), proof)?;
    }
    let root = prove(&batch, 0, 4, Some(&dir))?;
    verify(&batch.statement().unwrap(), &root)?;
    fs::copy(dir.join("node-0-2"), dir.join("node-2-2"))?;
    assert!(prove(&batch, 0, 4, Some(&dir)).is_err());
    batch.rows[0].stake = 4;
    assert!(
        prove(&batch, 0, 4, None)
            .unwrap_err()
            .to_string()
            .contains("insufficient stake")
    );
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn packed_full_roster() {
    init();
    let mut public: pq_statement::Statement =
        bincode::deserialize(include_bytes!("vectors/packed-1024.public")).unwrap();
    assert_eq!(public.context.seats, 1024);
    assert_eq!(public.context.bitmap, [u32::MAX; 32]);
    let proof = include_bytes!("vectors/packed-1024.proof");
    verify(&public, proof).unwrap();
    public.context.bitmap[31] ^= 1 << 31;
    assert!(verify(&public, proof).is_err());
}
