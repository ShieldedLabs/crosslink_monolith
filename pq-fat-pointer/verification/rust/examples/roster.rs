//! Test driver for the extracted roster admission function. File I/O is
//! intentionally outside the verified byte-slice contract.
use rust_roster::{admit, prefix_len};
use std::env;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

fn bounded(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut out)?;
    Ok(out)
}

fn main() -> io::Result<()> {
    let paths: Vec<_> = env::args_os().skip(1).collect();
    let regions = paths.first().is_some_and(|arg| arg == "--regions");
    let (pairs, rest) = paths[usize::from(regions)..].as_chunks::<2>();
    if pairs.is_empty() || !rest.is_empty() {
        return Err(io::Error::other(
            "usage: roster [--regions] STATEMENT PROOF [STATEMENT PROOF ...]",
        ));
    }
    for pair in pairs {
        let s = bounded(Path::new(&pair[0]), 238)?;
        let p = bounded(Path::new(&pair[1]), 1_048_576)?;
        let used = prefix_len(&s, &p);
        if regions {
            match admit(&s, &p) {
                None if used == 0 => println!("reject"),
                Some((rows, hints, body))
                    if used == rows.len() + hints.len()
                        && rows.iter().chain(hints).chain(body).eq(p.iter()) =>
                {
                    println!("{used} {} {} {}", rows.len(), hints.len(), body.len());
                }
                _ => return Err(io::Error::other("inconsistent proof regions")),
            }
        } else if used == 0 {
            println!("reject");
        } else {
            println!("{used}");
        }
    }
    Ok(())
}
