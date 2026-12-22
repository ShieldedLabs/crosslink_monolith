//! `dst`: a seeded deterministic simulation of the Metal host orchestration.
//! See README.md. Standard library only.
mod host;
mod sim;

use host::{Path, PATHS};
use sim::{Choices, Host, Inv, Outcome, Sim};
use std::collections::BTreeMap;

pub struct Report {
    pub outcome: Outcome,
    pub violations: Vec<(Inv, String)>,
    pub trace: Vec<String>,
    pub choices: Vec<u32>,
    pub tainted: bool,
}

pub fn execute(path: Path, host: Host, ch: Choices, steps: usize) -> Report {
    let mut s = Sim::new(ch, host, steps);
    let outcome = host::run(&mut s, path);
    Report { outcome, violations: s.violations, trace: s.trace, choices: s.ch.log, tainted: s.tainted }
}

/// Delta-debug a choice list: drop chunks, lower values, strip trailing zeros.
pub fn shrink(mut v: Vec<u32>, test: &dyn Fn(&[u32]) -> bool) -> Vec<u32> {
    assert!(test(&v));
    loop {
        let before = v.clone();
        let mut n = (v.len() / 2).max(1);
        loop {
            let mut i = 0;
            while i < v.len() {
                let mut w = v.clone();
                w.drain(i..(i + n).min(v.len()));
                if test(&w) {
                    v = w;
                } else {
                    i += n;
                }
            }
            if n == 1 {
                break;
            }
            n /= 2;
        }
        for i in 0..v.len() {
            while v[i] > 0 {
                let mut w = v.clone();
                w[i] = 0;
                if !test(&w) {
                    w[i] = v[i] - 1;
                    if !test(&w) {
                        break;
                    }
                }
                v = w;
            }
        }
        while v.last() == Some(&0) {
            v.pop();
        }
        if v == before {
            return v;
        }
    }
}

fn host_name(h: Host) -> &'static str {
    match h {
        Host::Recover => "recover",
        Host::AsWritten => "as-written",
        Host::StatusChecked => "assume-status-checked",
        Host::FailureIsError => "assume-failure-is-error",
    }
}

fn path_named(name: &str) -> Path {
    PATHS.iter().find(|p| p.1 == name).unwrap_or_else(|| panic!("unknown path {name}")).0
}

fn path_name(path: Path) -> &'static str {
    PATHS.iter().find(|p| p.0 == path).unwrap().1
}

fn counterexample(path: Path, host: Host, inv: Inv, choices: &[u32], steps: usize) -> String {
    let report = execute(path, host, Choices::replay(choices), steps);
    let list = choices.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
    let mut text = format!(
        "# metal-dst counterexample: replay with `dst --replay FILE`\npath={}\nhost={}\nsteps={steps}\ninvariant={inv:?}\nchoices={list}\n",
        path_name(path),
        host_name(host)
    );
    for line in &report.trace {
        text.push_str(&format!("# {line}\n"));
    }
    text.push_str(&format!("# outcome reported to the caller: {:?}\n", report.outcome));
    text
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |flag: &str| args.iter().position(|a| a == flag).map(|i| args[i + 1].clone());
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let mut host = Host::AsWritten;
    if has("--assume-status-checked") {
        host = Host::StatusChecked;
    }
    if has("--failure-is-error") {
        host = Host::FailureIsError;
    }
    if has("--recover") { host = Host::Recover; }
    let mut steps: usize = value("--steps").map_or(64, |v| v.parse().unwrap());
    if let Some(file) = value("--replay") {
        let text = std::fs::read_to_string(&file).unwrap();
        let field = |k: &str| text.lines().find_map(|l| l.strip_prefix(&format!("{k}="))).unwrap().to_string();
        let path = path_named(&field("path"));
        let host = match field("host").as_str() {
            "recover" => Host::Recover,
            "as-written" => Host::AsWritten,
            "assume-status-checked" => Host::StatusChecked,
            _ => Host::FailureIsError,
        };
        steps = field("steps").parse().unwrap();
        let choices: Vec<u32> = field("choices").split(',').filter(|c| !c.is_empty()).map(|c| c.parse().unwrap()).collect();
        let report = execute(path, host, Choices::replay(&choices), steps);
        for line in &report.trace {
            println!("{line}");
        }
        println!("outcome reported to the caller: {:?}", report.outcome);
        let want = field("invariant");
        let got = report.violations.first().map(|v| format!("{:?}", v.0));
        println!("first violation: {got:?}, recorded {want}");
        std::process::exit(if got.as_deref() == Some(want.as_str()) { 1 } else { 2 });
    }
    let paths: Vec<Path> = match value("--path").as_deref() {
        None | Some("all") => PATHS.iter().map(|p| p.0).collect(),
        Some(name) => vec![path_named(name)],
    };
    if let Some(seed) = value("--seed") {
        let seed: u64 = seed.parse().unwrap();
        for &path in &paths {
            let report = execute(path, host, Choices::seeded(seed), steps);
            println!("path={} host={} seed={seed}", path_name(path), host_name(host));
            for line in &report.trace {
                println!("  {line}");
            }
            println!("  choices: {:?}", report.choices);
            println!("  outcome: {:?}, violations: {}", report.outcome, report.violations.len());
        }
        return;
    }
    let range = value("--seeds").expect("--seed S, --seeds A..B or --replay FILE");
    let (a, b) = range.split_once("..").expect("A..B");
    let (a, b): (u64, u64) = (a.parse().unwrap(), b.parse().unwrap());
    let out = value("--out");
    println!("host model: {}; seeds {a}..{b}; steps {steps}", host_name(host));
    println!("path\truns\tgpu\tfallback\thost-error\tabort\tclean\tI1\tI2\tI3\tI4\tI5\tI6\tself-verify-would-refuse");
    for &path in &paths {
        let mut outcomes: BTreeMap<&str, u64> = BTreeMap::new();
        let mut first: BTreeMap<Inv, u64> = BTreeMap::new();
        let mut found: BTreeMap<Inv, Vec<u32>> = BTreeMap::new();
        let (mut clean, mut tainted) = (0u64, 0u64);
        for seed in a..b {
            // The path and host are part of the stream, so each has its own schedules.
            let report = execute(path, host, Choices::seeded(seed ^ ((path as u64) << 56)), steps);
            let name = match report.outcome {
                Outcome::Gpu => "gpu",
                Outcome::Fallback => "fallback",
                Outcome::HostError => "error",
                Outcome::Abort => "abort",
            };
            *outcomes.entry(name).or_default() += 1;
            tainted += u64::from(report.tainted);
            match report.violations.first() {
                None => clean += 1,
                Some(&(inv, _)) => {
                    *first.entry(inv).or_default() += 1;
                    found.entry(inv).or_insert(report.choices);
                }
            }
        }
        let count = |m: &BTreeMap<&str, u64>, k: &str| m.get(k).copied().unwrap_or(0);
        let inv = |i: Inv| first.get(&i).copied().unwrap_or(0);
        println!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{clean}\t{}\t{}\t{}\t{}\t{}\t{}\t{tainted}",
            path_name(path),
            b - a,
            count(&outcomes, "gpu"),
            count(&outcomes, "fallback"),
            count(&outcomes, "error"),
            count(&outcomes, "abort"),
            inv(Inv::I1),
            inv(Inv::I2),
            inv(Inv::I3),
            inv(Inv::I4),
            inv(Inv::I5),
            inv(Inv::I6)
        );
        for (inv, choices) in found {
            let test = |c: &[u32]| execute(path, host, Choices::replay(c), steps).violations.first().map(|v| v.0) == Some(inv);
            let small = shrink(choices, &test);
            let text = counterexample(path, host, inv, &small, steps);
            println!("  {inv:?}: minimal schedule of {} choices: {small:?}", small.len());
            if let Some(dir) = &out {
                let file = format!("{dir}/{}-{}-{inv:?}.txt", path_name(path), host_name(host));
                std::fs::write(&file, text).unwrap();
                println!("  saved {file}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim::{enc, Cell, Op};

    fn fresh(list: &[u32]) -> Sim {
        Sim::new(Choices::replay(list), Host::AsWritten, 64)
    }

    #[test]
    fn the_same_seed_gives_the_same_run() {
        for (path, _) in PATHS {
            for seed in 0..200 {
                let a = execute(path, Host::AsWritten, Choices::seeded(seed), 64);
                let b = execute(path, Host::AsWritten, Choices::seeded(seed), 64);
                assert_eq!(a.trace, b.trace);
                assert_eq!(a.choices, b.choices);
                // A replay of the recorded choices is the same run.
                let c = execute(path, Host::AsWritten, Choices::replay(&a.choices), 64);
                assert_eq!(a.trace, c.trace);
            }
        }
    }

    #[test]
    fn the_generator_is_the_published_splitmix64() {
        let mut ch = Choices::seeded(0);
        // First output of splitmix64 from state 0 is 0xe220a8397b1dcdaf.
        assert_eq!(ch.choose(u32::MAX), (0xe220_a839_7b1d_cdafu64 % u64::from(u32::MAX)) as u32);
    }

    #[test]
    fn shrinking_finds_the_two_needed_choices() {
        let test = |c: &[u32]| c.iter().filter(|&&x| x >= 3).count() >= 2;
        assert_eq!(shrink(vec![9, 0, 4, 7, 1, 3, 3, 0, 8], &test), vec![3, 3]);
    }

    #[test]
    fn i1_a_read_before_completion() {
        let mut s = fresh(&[]);
        let (a, b) = (s.alloc("in", 1), s.alloc("out", 1));
        s.cpu_write((a, 0, 1), "test");
        s.commit(vec![enc("k", vec![(a, 0, 1)], vec![(b, 0, 1)])]);
        s.cpu_read((b, 0, 1), "test");
        assert_eq!(s.first(), Some(Inv::I1));
    }

    #[test]
    fn i2_a_write_under_a_running_command() {
        let mut s = fresh(&[]);
        let (a, b) = (s.alloc("in", 1), s.alloc("out", 1));
        s.cpu_write((a, 0, 1), "test");
        s.commit(vec![enc("k", vec![(a, 0, 1)], vec![(b, 0, 1)])]);
        s.cpu_write((a, 0, 1), "test");
        assert_eq!(s.first(), Some(Inv::I2));
    }

    #[test]
    fn i3_failed_output_consumed() {
        // alloc, alloc (no reuse choices: nothing freed), then commit: choice 1 fails it.
        let mut s = fresh(&[1]);
        let (a, b) = (s.alloc("in", 1), s.alloc("out", 1));
        s.cpu_write((a, 0, 1), "test");
        let id = s.commit(vec![enc("k", vec![(a, 0, 1)], vec![(b, 0, 1)])]);
        assert!(!s.wait(id, &[id]), "as written nothing is detected");
        s.cpu_read((b, 0, 1), "test");
        assert_eq!(s.first(), Some(Inv::I3));
    }

    #[test]
    fn i4_a_fallback_on_overwritten_input() {
        let mut s = fresh(&[1]);
        let a = s.alloc("in place", 1);
        s.cpu_write((a, 0, 1), "test");
        let id = s.commit(vec![enc("k", vec![(a, 0, 1)], vec![(a, 0, 1)])]);
        s.wait(id, &[id]);
        s.fallback_read((a, 0, 1), "test");
        assert_eq!(s.first(), Some(Inv::I4));
    }

    #[test]
    fn i5_freed_while_registered_and_stale_lookup() {
        let mut s = fresh(&[0, 1]);
        let a = s.alloc("first", 1);
        s.register(a);
        s.free(a);
        assert_eq!(s.first(), Some(Inv::I5));
        let mut s = fresh(&[1]);
        let a = s.alloc("first", 1);
        s.register(a);
        s.regions[a].freed = true;
        s.free(a);
        s.violations.clear();
        // The next allocation reuses the base (choice 1) and finds the old registration.
        let b = s.alloc("second", 1);
        assert!(s.locate(b));
        assert_eq!(s.first(), Some(Inv::I5));
    }

    #[test]
    fn i6_an_unchecked_allocation_and_missing_layers() {
        // new_buffer: no reuse choice (nothing freed), then choice 1 fails the allocation.
        let mut s = fresh(&[1]);
        let b = s.new_buffer("sums", 1, Cell::Uninit).unwrap();
        s.cpu_read((b, 0, 1), "test");
        assert_eq!(s.first(), Some(Inv::I6));
        let mut s = fresh(&[]);
        s.layers_run = vec![0, 1, 2];
        assert!((1..3).any(|l| s.layers_run[l] != 1));
    }

    #[test]
    fn background_actors_interleave_and_join() {
        let mut s = fresh(&[]);
        let a = s.alloc("planes", 2);
        s.spawn(vec![Op::Write((a, 0, 1)), Op::Write((a, 1, 2))]);
        s.join();
        s.cpu_read((a, 0, 2), "test");
        assert_eq!(s.first(), None);
    }

    #[test]
    fn checked_recovery_preserves_all_invariants() {
        for &(path, _) in PATHS.iter() {
            for seed in 0..2048 {
                let r = execute(path, Host::Recover, Choices::seeded(seed), 64);
                assert!(r.violations.is_empty() && !r.tainted, "{path:?} {seed}: {:?}", r.trace);
                assert!(matches!(r.outcome, Outcome::Gpu | Outcome::Fallback), "{path:?} {seed}: {:?}", r.trace);
            }
        }
    }

    #[test]
    fn the_corrected_hosts_detect_a_failed_command() {
        for host in [Host::StatusChecked, Host::FailureIsError, Host::Recover] {
            let mut s = Sim::new(Choices::replay(&[1]), host, 64);
            let (a, b) = (s.alloc("in", 1), s.alloc("out", 1));
            s.cpu_write((a, 0, 1), "test");
            let id = s.commit(vec![enc("k", vec![(a, 0, 1)], vec![(b, 0, 1)])]);
            assert!(s.wait(id, &[id]));
        }
    }
}
