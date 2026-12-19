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
