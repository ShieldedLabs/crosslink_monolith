//! The CLI verifier runs in a fresh process with only the ordered public
//! statements and the merged certificate. All signing keys are test fixtures.
use pq_blincs::FixtureKey;
use pq_statement::{Batch, Context, PRECOMMIT, Seat, Vote};
use std::{fs, path::PathBuf, process::Command};

struct Workspace(PathBuf);

impl Workspace {
    fn new(case: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("flat-merge-{case}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn run(&self, args: &[&str], expected: bool) {
        let out = Command::new(env!("CARGO_BIN_EXE_crosslink-engine"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap();
        // A panic, signal, or crash is never an acceptable rejection.
        assert_eq!(
            out.status.code(),
            Some(if expected { 0 } else { 1 }),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr),
        );
    }

    fn child(&self, keys: &[FixtureKey], height: u64, public: &str, proof: &str) {
        let vote = Vote {
            namespace: [9; 32],
            tfc_hash: [42; 32],
            height,
            round: PRECOMMIT | 2,
        };
        let mut bitmap = [0; 32];
        bitmap[0] = (1 << keys.len()) - 1;
        let batch = Batch {
            context: Context {
                vote,
                bitmap,
                seats: keys.len() as u16,
            },
            rows: keys
                .iter()
                .map(|sk| {
                    let pk = sk.public();
                    Seat {
                        key: pk.to_vec(),
                        stake: 1,
                        signature: Some(sk.sign(&vote.message(&pk)).to_vec()),
                    }
                })
                .collect(),
        };
        fs::write(
            self.0.join(public),
            bincode::serialize(&batch.statement().unwrap()).unwrap(),
        )
        .unwrap();
        fs::write(self.0.join("input"), bincode::serialize(&batch).unwrap()).unwrap();
        self.run(&["flat", "prove", "input", proof], true);
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn resident_proofs_match_independent_jobs() {
    let work = Workspace::new("resident");
    let keys = [FixtureKey::new([17; 32]), FixtureKey::new([18; 32])];
    work.child(&keys[..1], 10, "a", "pa");
    fs::rename(work.0.join("input"), work.0.join("small")).unwrap();
    work.child(&keys, 11, "b", "pb");
    work.run(
        &[
            "flat",
            "prove-many",
            "small",
            "x",
            "input",
            "y",
            "small",
            "z",
        ],
        true,
    );
    for (proof, reference) in [("x", "pa"), ("y", "pb"), ("z", "pa")] {
        assert_eq!(
            fs::read(work.0.join(proof)).unwrap(),
            fs::read(work.0.join(reference)).unwrap()
        );
    }
    work.run(&["flat", "verify", "a", "x"], true);
    work.run(&["flat", "verify", "b", "y"], true);
    work.run(&["flat", "verify", "a", "y"], false);
    for file in ["a", "input"] {
        let mut data = fs::read(work.0.join(file)).unwrap();
        data.push(0);
        fs::write(work.0.join("extra"), data).unwrap();
        if file == "a" {
            work.run(&["flat", "verify", "extra", "x"], false);
        } else {
            work.run(&["flat", "prove", "extra", "bad"], false);
        }
    }
    work.run(&["flat", "prove-many", "small", "bad", "input"], false);
    assert!(!work.0.join("bad").exists());
    // A later input must never be truncated by an earlier output.
    let before = fs::read(work.0.join("input")).unwrap();
    work.run(&["flat", "prove-many", "small", "input"], false);
    assert_eq!(fs::read(work.0.join("input")).unwrap(), before);
}

#[test]
#[ignore = "two different 30-signer votes at the packed workspace threshold"]
fn resident_workspace_survives_vote_and_size_changes() {
    let work = Workspace::new("workspace");
    let keys: Vec<_> = (0..30).map(|i| FixtureKey::new([i; 32])).collect();
    for (count, height, input, public, proof) in [
        (30, 10, "a", "sa", "pa"),
        (30, 11, "b", "sb", "pb"),
        (1, 12, "c", "sc", "pc"),
    ] {
        work.child(&keys[..count], height, public, proof);
        fs::rename(work.0.join("input"), work.0.join(input)).unwrap();
    }
    work.run(
        &["flat", "prove-many", "a", "w", "b", "x", "c", "y", "a", "z"],
        true,
    );
    for (proof, reference) in [("w", "pa"), ("x", "pb"), ("y", "pc"), ("z", "pa")] {
        assert_eq!(
            fs::read(work.0.join(proof)).unwrap(),
            fs::read(work.0.join(reference)).unwrap()
        );
    }
    work.run(&["flat", "verify", "sb", "x"], true);
    work.run(&["flat", "verify", "sa", "x"], false);
}

#[test]
fn resident_merges_check_every_job() {
    let work = Workspace::new("resident-parent");
    let keys = [FixtureKey::new([27; 32]), FixtureKey::new([28; 32])];
    work.child(&keys[..1], 10, "a", "pa");
    work.child(&keys[..1], 11, "b", "pb");
    work.child(&keys, 12, "c", "pc");
    work.run(&["merge", "prove", "base", "a", "pa", "b", "pb"], true);
    let jobs = ["merge", "prove-many", "2"];
    let first = ["x", "a", "pa", "b", "pb"];
    let second = ["y", "b", "pb", "a", "pa"];
    work.run(&[&jobs[..], &first, &second].concat(), true);
    let read = |path: &str| fs::read(work.0.join(path)).unwrap();
    assert_eq!(read("base"), read("x"));
    assert_ne!(read("x"), read("y"));
    work.run(&["merge", "verify", "x", "a", "b"], true);
    work.run(&["merge", "verify", "y", "b", "a"], true);
    work.run(&["merge", "verify", "y", "a", "b"], false);
    // A bad child or a new shape after a good job must still be rejected.
    for (i, bad) in [["bad", "b", "pa", "a", "pa"], ["bad", "c", "pc", "c", "pc"]]
        .into_iter()
        .enumerate()
    {
        let name = format!("ok-{i}");
        let valid = [name.as_str(), "a", "pa", "b", "pb"];
        work.run(&[&jobs[..], &valid, &bad].concat(), false);
        assert_eq!(read(&name), read("base"));
        assert!(!work.0.join("bad").exists());
    }
    work.run(&[&jobs[..], &["x", "b", "pb", "a", "pa"]].concat(), false);
    assert_eq!(read("x"), read("base"));
    work.run(&jobs, false);
    work.run(&[&jobs[..], &first[..4]].concat(), false);
    work.run(&["merge", "prove-many", "1", "bad", "a", "pa"], false);
    work.run(&["merge", "prove-many", "9"], false);
    work.run(&["merge", "prove-many", "not-a-number"], false);
}

#[test]
fn two_votes_on_the_same_roster() {
    let work = Workspace::new("two");
    let keys = [FixtureKey::new([23; 32])];
    work.child(&keys, 10, "a", "pa");
    work.child(&keys, 11, "b", "pb");
    work.run(&["merge", "prove", "bad", "a", "pa", "b", "pa"], false);
    assert!(!work.0.join("bad").exists());
    work.run(&["merge", "prove", "root", "a", "pa", "b", "pb"], true);
    for file in ["input", "pa", "pb"] {
        fs::remove_file(work.0.join(file)).unwrap();
    }
    work.run(&["merge", "verify", "root", "a", "b"], true);
    work.run(&["merge", "verify", "root", "b", "a"], false);
    work.run(&["merge", "verify", "root", "a", "a"], false);
    work.run(&["merge", "verify", "root", "a"], false);
    work.run(&["merge", "verify", "root", "a", "b", "a"], false);

    let mut bytes = fs::read(work.0.join("root")).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(work.0.join("bad"), bytes).unwrap();
    work.run(&["merge", "verify", "bad", "a", "b"], false);
}

#[test]
#[ignore = "CPU sweep across all parent arities and mixed WHIR lane counts"]
fn mixed_lanes_at_each_arity() {
    let work = Workspace::new("sweep");
    // Four and six signers share stack log 20 with 36 and 48 lanes.
    let keys: Vec<_> = (0..6).map(|i| FixtureKey::new([i; 32])).collect();
    work.child(&keys[..4], 10, "a", "pa");
    work.child(&keys, 11, "b", "pb");
    let mut prove = vec!["merge", "prove", "root", "a", "pa"];
    let mut verify = vec!["merge", "verify", "root", "a"];
    // Repeat these two statements to isolate arity from signing time.
    for n in 2..=9 {
        let (s, p) = if n % 2 == 0 { ("b", "pb") } else { ("a", "pa") };
        prove.extend([s, p]);
        verify.push(s);
        work.run(&prove, n <= 8);
        work.run(&verify, n <= 8);
    }
}
