use crosslink_lean::{GROUPS, group, prove, verify};
use pq_statement::{Batch, Statement};
const PROOF: &[u8] = include_bytes!("vectors/pair.proof");
fn batch() -> Batch {
    bincode::deserialize(include_bytes!("vectors/pair.batch")).unwrap()
}

#[test]
fn certificate_binds_all_public_inputs() {
    let statement: Statement = bincode::deserialize(include_bytes!("vectors/pair.public")).unwrap();
    assert_eq!(batch().statement().unwrap(), statement);
    verify(&statement, PROOF).unwrap();
    let mutations: &[fn(&mut Statement)] = &[
        |s| s.roster[0] ^= 1,
        |s| s.context.vote.namespace[0] ^= 1,
        |s| s.context.vote.tfc_hash[0] ^= 1,
        |s| s.context.vote.round += 1,
        |s| s.context.vote.height += 1,
        |s| s.context.bitmap[0] ^= 1,
        |s| s.context.seats = 3,
    ];
    for mutate in mutations {
        let mut changed = statement.clone();
        mutate(&mut changed);
        assert!(verify(&changed, PROOF).is_err());
    }
    for i in [0, PROOF.len() / 2, PROOF.len() - 1] {
        let mut corrupted = PROOF.to_vec();
        corrupted[i] ^= 1;
        assert!(verify(&statement, &corrupted).is_err());
    }
    for len in [0, 24, PROOF.len() - 1] {
        assert!(verify(&statement, &PROOF[..len]).is_err());
    }
}

#[test]
fn preflight_rejects_bad_votes_and_exact_two_thirds() {
    let mut b = batch();
    b.rows[1].signature = None;
    b.context.bitmap[0] = 1;
    assert!(
        prove(&b, 0, 2, None)
            .unwrap_err()
            .to_string()
            .contains("insufficient stake")
    );
    let mut b = batch();
    b.rows[0].signature.as_mut().unwrap()[817] ^= 1;
    assert!(
        prove(&b, 0, 2, None)
            .unwrap_err()
            .to_string()
            .contains("invalid BLINCS")
    );
}

#[test]
#[ignore = "generates recursive proofs on CPU"]
fn distributed_aggregation() -> anyhow::Result<()> {
    use std::fs;
    let b = batch();
    let dir = std::env::temp_dir().join(format!("crosslink-proofs-{}", std::process::id()));
    fs::create_dir(&dir)?;
    for i in 0..2 {
        for g in 0..GROUPS {
            fs::write(dir.join(format!("group-{i}-{g}")), group(&b, i, g)?)?;
        }
        let entry = prove(&b, i, 1, Some(&dir))?;
        fs::write(dir.join(format!("node-{i}-1")), entry)?;
    }
    let root = prove(&b, 0, 2, Some(&dir))?;
    verify(&b.statement().unwrap(), &root)?;
    // Reusing the first proof for a second roster position must fail.
    fs::copy(dir.join("node-0-1"), dir.join("node-1-1"))?;
    assert!(prove(&b, 0, 2, Some(&dir)).is_err());
    fs::remove_dir_all(dir)?;
    Ok(())
}
