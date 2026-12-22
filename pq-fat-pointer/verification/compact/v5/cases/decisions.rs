//! Test-only reader for the inputs emitted by DriverCases.lean.
//! Staged as an example inside a disposable build of the engine.
use anyhow::{Result, ensure};
use crosslink_engine::flat::v5;
use std::{env, fs, io::Read, path::Path};

fn number(buf: &mut &[u8]) -> Result<usize> {
    let mut word = [0; 8];
    buf.read_exact(&mut word)?;
    Ok(usize::try_from(u64::from_le_bytes(word))?)
}

fn check(request: &[u8]) -> Result<bool> {
    let mut bytes = request;
    let version = number(&mut bytes)?;
    let profile = number(&mut bytes)?;
    let args = number(&mut bytes)?;
    let st = number(&mut bytes)?;
    let p = number(&mut bytes)?;
    ensure!(args.checked_add(st).and_then(|n| n.checked_add(p)) == Some(bytes.len()));
    let (params, rest) = bytes.split_at(args);
    let (statement, packet) = rest.split_at(st);
    let result = compact::verify::<v5::Native>(version, profile, params, statement, packet);
    if (version, profile, params) == (5, 1, &[1u8, 1, 0, 0][..]) {
        ensure!(result == v5::verify(statement, packet));
    }
    Ok(result)
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().collect();
    ensure!(args.len() == 3);
    let dir = Path::new(&args[1]);
    let cases = fs::read_to_string(&args[2])?;
    let mut count = 0;
    for line in cases.lines() {
        let (name, _) = line
            .split_once('\t')
            .ok_or_else(|| anyhow::anyhow!("missing label"))?;
        ensure!(!name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'));
        let verified = check(&fs::read(dir.join(name))?)?;
        println!("{name}\t{verified}");
        count += 1;
    }
    ensure!(count > 0 && count == fs::read_dir(dir)?.count());
    Ok(())
}
