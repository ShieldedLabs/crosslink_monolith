//! Independent calculation on public lengths. The cost vectors are examples,
//! including nonzero quantum counters to check every component of the meter.
use std::{env, fs};

fn check(label: &str, statement: u64, certificate: u64) {
    let bytes = 1 + statement + certificate;
    for path in ["preload", "call"] {
        for workload in ["base", "work"] {
            let mut count = [bytes + 1, 8 * bytes, 8 * bytes, 0, 0, 0, 0, 0, 0];
            if path == "call" {
                count[5] += 1;
            }
            if workload == "work" {
                let service = [2, 3, 5, 7, 11, 13, 17, 19, 23];
                let work = [29, 31, 37, 41, 43, 47, 53, 59, 61];
                for index in 0..count.len() {
                    count[index] += work[index];
                    if path == "call" {
                        count[index] += service[index];
                    }
                }
            }
            print!("{label}\t{path}\t{workload}");
            for value in count {
                print!("\t{value}");
            }
            println!();
        }
    }
}

fn main() -> std::io::Result<()> {
    for f in env::args().skip(1) {
        let len = |ext: &str| fs::metadata(format!("{f}.{ext}")).map(|m| m.len());
        check(&f, len("public")?, len("v4")?);
    }
    check("absent", 0, 0);
    check("empty", 0, 0);
    for bytes in [1_u64 << 20, (1 << 20) + 1] {
        check(&format!("proof-{bytes}"), 238, bytes);
    }
    Ok(())
}
