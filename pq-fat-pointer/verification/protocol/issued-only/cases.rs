//! Independent public comparator for the M3-08 tests. The full verifier
//! runs separately. Synthetic histories never authorize real submissions.
use std::{env, fs};

#[derive(Clone, Copy, PartialEq)]
struct Entry<'a> {
    version: u8,
    profile: u8,
    parameters: &'a [u8],
    statement: &'a [u8],
    proof: &'a [u8],
}

#[derive(Clone, Copy)]
enum Event<'a> {
    Honest(Entry<'a>),
    Import,
    Private,
    Submission,
    Failure,
}

fn obligation(
    accepts: bool,
    target: Entry<'_>,
    timeline: &[Event<'_>],
    cutoff: usize,
) -> &'static str {
    if !accepts {
        return "reject";
    }
    for event in timeline.iter().take(cutoff) {
        if let Event::Honest(earlier) = event {
            if earlier == &target {
                return "prior";
            }
        }
    }
    "extract"
}

fn changed(bytes: &[u8], index: usize) -> Vec<u8> {
    let mut out = bytes.to_owned();
    out[index] ^= 1;
    out
}

fn main() {
    use Event::*;
    let stem = env::args().nth(1).expect("expected fixture stem");
    let statement = fs::read(format!("{stem}.public")).unwrap();
    let proof = fs::read(format!("{stem}.v4")).unwrap();
    assert_eq!(statement.len(), 238);
    assert_eq!(&proof[..8], b"CFP\x04\x01\x01\x00\x00");
    assert_eq!(
        u32::from_le_bytes(proof[8..12].try_into().unwrap()) as usize + 12,
        proof.len()
    );
    let q = Entry {
        version: 4,
        profile: 1,
        parameters: &[1, 1, 0, 0],
        statement: &statement,
        proof: &proof,
    };
    let report = |name: &str, events: &[Event<'_>], cutoff: usize, yes| {
        println!("{stem}\t{name}\t{}", obligation(yes, q, events, cutoff));
    };
    let test = |name: &str, events: &[Event<'_>]| report(name, events, events.len(), true);
    let pair = |name: &str, e: Entry<'_>| test(name, &[Honest(e)]);
    test("exact", &[Honest(q)]);
    test("duplicate", &[Honest(q), Honest(q)]);
    test("absent", &[]);
    test("import", &[Import]);
    test("private", &[Private]);
    test("submission", &[Submission, Submission]);
    test("failed", &[Failure]);
    report("future", &[Import, Submission, Honest(q)], 1, true);
    report("earlier", &[Honest(q), Submission, Import], 1, true);
    pair("version", Entry { version: 5, ..q });
    pair("profile", Entry { profile: 2, ..q });
    pair(
        "suite",
        Entry {
            parameters: &[0, 1, 0, 0],
            ..q
        },
    );
    pair(
        "parameters",
        Entry {
            parameters: &[1, 1, 0, 0, 0],
            ..q
        },
    );
    for (name, i) in [("vote", 0), ("seats", 76), ("bitmap", 78), ("root", 206)] {
        pair(
            name,
            Entry {
                statement: &changed(&statement, i),
                ..q
            },
        );
    }
    pair(
        "short-statement",
        Entry {
            statement: &statement[..237],
            ..q
        },
    );
    let mut long = statement.clone();
    long.push(0);
    pair(
        "long-statement",
        Entry {
            statement: &long,
            ..q
        },
    );
    for (name, i) in [
        ("proof-first", 0),
        ("proof-middle", proof.len() / 2),
        ("proof-last", proof.len() - 1),
    ] {
        pair(
            name,
            Entry {
                proof: &changed(&proof, i),
                ..q
            },
        );
    }
    pair(
        "short-proof",
        Entry {
            proof: &proof[..proof.len() - 1],
            ..q
        },
    );
    let mut extra = proof.clone();
    extra.push(0);
    pair("long-proof", Entry { proof: &extra, ..q });
    let other = changed(&statement, 78);
    let mask = Honest(Entry {
        statement: &other,
        ..q
    });
    test(
        "split-across-records",
        &[
            mask,
            Honest(Entry {
                proof: &changed(&proof, 12),
                ..q
            }),
        ],
    );
    test("miss-then-hit", &[mask, Import, Honest(q)]);
    report("rejected-exact", &[Honest(q)], 1, false);
    report("rejected-absent", &[], 0, false);
}
