#!/usr/bin/env python3
"""Instrument a disposable engine checkout for Linux allocation snapshots."""
from pathlib import Path
import sys

ROOT = Path(sys.argv[1]).resolve(strict=True)
ALLOC = ROOT / 'upstream/crates/allocator'
if (ROOT / 'Cargo.toml').read_text().count('name = "crosslink-engine"') != 1:
    raise SystemExit('pass the path to a scratch engine after setup.sh')
if not (ROOT / '.scratch-profile').is_file():
    raise SystemExit('expected the .scratch-profile marker inside a disposable copy')


def change(path, original, replacement, n=1):
    s = path.read_text()
    if s.count(original) != n:
        raise ValueError((path, original, s.count(original)))
    path.write_text(s.replace(original, replacement))


def snapshot(path, literal, label, before=False):
    s = path.read_text()
    needle, = [x for x in s.splitlines() if literal in x]
    pad = needle[:len(needle) - len(needle.lstrip())]
    call = pad + f'allocator::memstage("{label}");'
    change(path, needle, '\n'.join([call, needle] if before else [needle, call]))


change(ALLOC / 'Cargo.toml', 'tikv-jemalloc-sys.workspace = true',
       'tikv-jemalloc-sys = {workspace = true, features = ["stats"]}')
with (ALLOC / 'src/lib.rs').open('a') as file:
    file.write(r'''
// Scratch stage profile. No results from this build are used for timing.
pub fn memstage(stage: &str) {
    use std::ffi::CStr;
    fn get(name: &'static CStr) -> usize {
        let mut val = 0usize;
        let mut len = std::mem::size_of::<usize>();
        // SAFETY: each requested stat is size_t and val is an allocated usize.
        let r = unsafe { tikv_jemalloc_sys::mallctl(name.as_ptr(), (&raw mut val).cast(), &mut len, null_mut(), 0) };
        assert_eq!(r,0,"{name:?} not returned");
        val
    }
    let mut epoch = 1u64;
    // SAFETY: jemalloc's epoch is a uint64_t. Refresh before reading.
    let r = unsafe { tikv_jemalloc_sys::mallctl(c"epoch".as_ptr(), null_mut(), null_mut(), (&raw mut epoch).cast(), 8) };
    assert_eq!(r,0);
    let a=get(c"stats.allocated") / 1024;
    let active=get(c"stats.active") / 1024;
    let resident=get(c"stats.resident") / 1024;
    let retained=get(c"stats.retained") / 1024;
    let file=std::fs::read_to_string("/proc/self/status").unwrap();
    let k=|key: &str| file.lines().find(|s|s.starts_with(key)).unwrap().split_ascii_whitespace().nth(1).unwrap().parse::<usize>().unwrap();
    eprintln!("mem,{stage},{a},{active},{resident},{retained},{},{},{}",k("VmRSS:"),k("VmHWM:"),k("VmSize:"));
}
''')

flat = ROOT / 'src/flat'
p = flat / 'full/proof.rs'
snapshot(p, 'let (data, staged) = p.for_commit()?;', 'before_witness', True)
snapshot(p, 'let q = ctx.witness(&calls, &words, &mut blocks, staged)?;', 'before_stack', True)
snapshot(p, 'drop((calls, words, blocks));', 'stack', True)
for stage in ('witness', 'commit', 'hash', 'arithmetic', 'linear', 'opening'):
    snapshot(p, f'mark("{stage}");', stage)
snapshot(p, 'let mut upper = [F::ZERO; 4];', 'compression', True)
snapshot(p, 'rows::reduce(&mut s, i, g, tape, table.rows, inputs, &factors)?;', 'after_rows')
for stage in ('prep', 'commit', 'hash', 'links', 'open'):
    snapshot(flat / 'mod.rs', f'mark("{stage}", &mut cpu, &mut wall);', 'flat_' + stage)
snapshot(flat / 'mod.rs', 'workspace.prepare(ctx.active());', 'flat_workspace')
snapshot(flat / 'v5.rs', 'let (st, mut data, signatures) = witness(batch)?;', 'flat_signatures')
snapshot(flat / 'v5.rs', 'drop(signatures);', 'flat_stack', True)
snapshot(flat / 'v5.rs', 'drop(signatures);', 'flat_drop_sources')
