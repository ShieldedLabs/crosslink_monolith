//! One leanVM proof for an ordered set of flat WHIR openings.
//! The public reductions and terminal basis evaluations stay native.
use super::{MAX_BYTES, Opening, RATE, reduce};
use anyhow::{Result, anyhow, bail, ensure};
use fiat_shamir_prover::merkle::hash_to_scalars;
use isa::Program;
use lean_vm_core::cpu::{from_scalar, prove, public_input_bytes};
use pq_statement::Statement;
use primitives::field::{F192 as F, g_pow};
use rayon::prelude::*;
use std::{cell::RefCell, fs, time::Instant};
use verifier::E;

const STREAM: usize = 512;
const MAX_CHILDREN: usize = 8;
const TAG: &[u8] = b"CLWHIR01";
type Hints = Vec<(&'static str, Vec<F>)>;

fn program(mu: usize, n: usize, lanes: Option<usize>) -> Program {
    let mut map = crosslink_lean::opening_constants();
    for (name, value) in [("FLAT_MU", mu), ("FLAT_COUNT", n), ("FLAT_STREAM", STREAM)] {
        map.insert(format!("{name}_PLACEHOLDER"), value.to_string());
    }
    let (_, whir) = include_str!("../../../lean/guest/recursion.py")
        .split_once("PACKED_PERM = PACKED_PERM_PLACEHOLDER")
        .unwrap();
    let (constants, main) = include_str!("../../guest/merge.py")
        .split_once("def check_flat")
        .unwrap();
    // When the public statements imply a single row width, compile only
    // that case. Pin the omitted lanes before removing the two dispatches.
    let (whir, rest) = whir
        .split_once("# ============================== inner-proof verification")
        .unwrap();
    let (_, pack) = rest.split_once("def pack_pair(").unwrap();
    let (pack, _) = pack.split_once("def aggregate_claims(").unwrap();
    // Ring switching is already part of the native reduction.
    let (head, rest) = whir.split_once("def eq_prefix_chain(").unwrap();
    let (_, tail) = rest.split_once("def fold_final_msg(").unwrap();
    let mut whir = format!("{head}\ndef fold_final_msg({tail}\n@inline\ndef pack_pair({pack}");
    if let Some(lanes) = lanes {
        let zeros = (1usize << verifier::INITIAL_FOLDING_FACTOR) - lanes;
        let pin = "assert log(zeros) < ZERO_LANES_CAP";
        assert_eq!(whir.matches(pin).count(), 1);
        whir = whir.replace(pin, &format!("{pin}\n    assert zeros == GEN ** {zeros}"));
        for call in [
            "level0_row(eqw, query, folds,",
            "level0_rows(eqw, query_a, query_b, folds,",
        ] {
            let dispatch =
                format!("match(log(zeros), range(0, ZERO_LANES_CAP), lambda z: {call} z))");
            assert_eq!(whir.matches(&dispatch).count(), 1);
            whir = whir.replace(
                &dispatch,
                &format!(
                    "match(log(zeros / GEN ** {zeros}), range(0, 1), lambda z: {call} z + {zeros}))"
                ),
            );
        }
    }
    let source = format!("from snark_lib import *\n{constants}\n{whir}\ndef check_flat{main}");
    let compiled = zkdsl_compiler::compile(
        &zkdsl_compiler::parse_with_replacements(&source, &map).expect("merge guest must parse"),
    );
    compiled.into()
}

struct Child {
    mu: usize,
    digest: [u8; 32],
    hints: Hints,
    record: Vec<u8>,
    roster_bytes: usize,
}

fn encode(point: &[E]) -> Vec<u8> {
    point
        .iter()
        .flat_map(|x| [x.c0, x.c1, x.c2])
        .flat_map(u64::to_le_bytes)
        .collect()
}

// With no supplied point, verify the entire child and collect the witness.
// With a point, only rebuild the public input. The caller MUST then verify
// the parent under the expected program, number and order of statements.
fn child(s: &Statement, proof: &[u8], supplied: Option<&[u8]>) -> Result<Child> {
    let Opening {
        mut transcript,
        shape,
        root,
        target,
        basis,
    } = reduce(s, proof)?;
    let mu = shape.mu;
    let (capacity, remaining) = transcript.opening_boundary();
    let mut header = hash_to_scalars(&root.0).to_vec();
    header.push(F::new(capacity[0], 0, 0));
    for &[a, b] in capacity[1..].as_chunks::<2>().0 {
        header.push(F::new(a, b, 0));
    }
    header.push(F::from(g_pow(shape.committed_len())));
    let mut hints = Vec::new();
    let mut record = Vec::new();
    let point = if let Some(bytes) = supplied {
        ensure!(
            remaining == 0 && bytes.len() == mu * 24,
            "invalid reduction or point length"
        );
        bytes
            .as_chunks::<24>()
            .0
            .iter()
            .map(|chunk| {
                let [a, b, c] = super::words(chunk);
                E::new(a, b, c)
            })
            .collect::<Vec<_>>()
    } else {
        let cut = proof.len() - remaining;
        let offset = transcript.scalars_read();
        let point = RefCell::new(Vec::new());
        verifier::verify_whir(
            &mut transcript,
            mu,
            shape.n_lanes,
            RATE,
            target,
            root,
            &|x| {
                point.borrow_mut().extend_from_slice(x);
                basis(x)
            },
        )?;
        let read = transcript.finish()?;
        let mut stream: Vec<_> = read.scalars[offset..]
            .iter()
            .copied()
            .map(from_scalar)
            .collect();
        ensure!(stream.len() <= STREAM, "opening stream too large");
        stream.resize(STREAM, F::ZERO);
        hints.push(("opening", stream));
        hints.extend(crosslink_lean::opening_witness(mu, shape.n_lanes, &read));
        let point = point.into_inner();
        ensure!(point.len() == mu, "missing terminal point");
        record.extend(&proof[..cut]);
        record.extend(encode(&point));
        point
    };
    let weight = basis(&point);
    let mut bytes: Vec<u8> = header
        .iter()
        .flat_map(|x| [x.c0, x.c1])
        .flat_map(u64::to_le_bytes)
        .collect();
    bytes.extend(encode(&[target, weight]));
    bytes.extend(encode(&point));
    bytes.resize(bytes.len().next_multiple_of(16), 0);
    let digest = keccak256::hash(&bytes);
    if supplied.is_none() {
        hints.push(("header", header));
        hints.push(("target", vec![from_scalar(target)]));
        hints.push(("basis", vec![from_scalar(weight)]));
    }
    Ok(Child {
        mu,
        digest,
        hints,
        record,
        roster_bytes: usize::from(s.context.seats) * super::ROSTER,
    })
}

fn binding(children: &[Child]) -> Result<[F; 2]> {
    ensure!(
        (2..=MAX_CHILDREN).contains(&children.len()),
        "expected 2 to 8 children"
    );
    ensure!(
        children.iter().all(|c| c.mu == children[0].mu),
        "different stack sizes"
    );
    let bytes: Vec<u8> = children.iter().flat_map(|c| c.digest).collect();
    Ok(hash_to_scalars(&keccak256::hash(&bytes)))
}

fn merge(program: &Program, children: Vec<Child>) -> Result<Vec<u8>> {
    let pi = binding(&children)?;
    let mut out = TAG.to_vec();
    let mut hints: Vec<(String, Vec<Vec<F>>)> = Vec::new();
    let first = &children[0];
    let roster = first.record[..first.roster_bytes].to_vec();
    for (i, child) in children.into_iter().enumerate() {
        // The common case is several votes from the same roster. Transmit
        // that roster once, retaining all signer-specific public digests.
        let reuse =
            i > 0 && child.roster_bytes == roster.len() && child.record.starts_with(&roster);
        let skip = if reuse { roster.len() } else { 0 };
        let record = &child.record[skip..];
        out.push(u8::from(reuse));
        out.extend(((record.len() - child.mu * 24) as u32).to_le_bytes());
        out.extend(record);
        for (name, values) in child.hints {
            if let Some((_, entries)) = hints.iter_mut().find(|(n, _)| n == name) {
                entries.push(values);
            } else {
                hints.push((name.into(), vec![values]));
            }
        }
    }
    let start = Instant::now();
    let (bytes, stats) = prove(program, &hints, pi, 1)?;
    eprintln!(
        "cycles={} committed={} vm_bytes={} vm_ms={:.3}",
        stats.cycles,
        stats.total_committed,
        bytes.len(),
        start.elapsed().as_secs_f64() * 1000.
    );
    out.extend(bytes);
    Ok(out)
}

fn take<'a>(data: &mut &'a [u8], size: usize) -> Result<&'a [u8]> {
    let (x, rest) = data
        .split_at_checked(size)
        .ok_or_else(|| anyhow!("short merge proof"))?;
    *data = rest;
    Ok(x)
}

fn verify(program: &Program, mu: usize, statements: &[Statement], bytes: &[u8]) -> Result<()> {
    let mut data = bytes
        .strip_prefix(TAG)
        .ok_or_else(|| anyhow!("bad merge format"))?;
    let mut parts = Vec::new();
    let mut first = None;
    for s in statements {
        let reuse = take(&mut data, 1)?[0];
        let len = u32::from_le_bytes(take(&mut data, 4)?.try_into()?) as usize;
        ensure!(len <= MAX_BYTES, "oversize child reduction");
        let record = take(&mut data, len)?;
        let size = usize::from(s.context.seats) * super::ROSTER;
        let prefix = match reuse {
            0 => {
                if first.is_none() {
                    first = Some(record.get(..size).ok_or_else(|| anyhow!("short roster"))?);
                }
                std::borrow::Cow::Borrowed(record)
            }
            1 => {
                let shared = first
                    .filter(|r| r.len() == size)
                    .ok_or_else(|| anyhow!("invalid roster reference"))?;
                std::borrow::Cow::Owned([shared, record].concat())
            }
            _ => bail!("invalid roster encoding"),
        };
        parts.push((s, prefix, take(&mut data, 24 * mu)?));
    }
    ensure!(data.len() <= MAX_BYTES, "oversize parent");
    let children = parts
        .into_par_iter()
        .map(|(s, p, x)| child(s, &p, Some(x)))
        .collect::<Result<Vec<_>>>()?;
    let pi = binding(&children)?;
    verifier::verify_execution(program.bytecode(), &public_input_bytes(&pi), data)?;
    Ok(())
}

fn shape(statements: &[Statement]) -> Result<(usize, Option<usize>)> {
    ensure!(
        (2..=MAX_CHILDREN).contains(&statements.len()),
        "expected 2 to 8 children"
    );
    let mut log = None;
    let mut lanes = None;
    for s in statements {
        s.context.check().map_err(anyhow::Error::msg)?;
        let n: usize = s
            .context
            .bitmap
            .iter()
            .map(|x| x.count_ones() as usize)
            .sum();
        ensure!(n > 0, "empty bitmap");
        let active = n * super::CALLS;
        let shape = super::stack_shape(active);
        let mu = shape.mu;
        if log.is_none() {
            lanes = Some(shape.n_lanes);
        }
        if lanes != Some(shape.n_lanes) {
            lanes = None;
        }
        ensure!(log.is_none_or(|m| m == mu), "different stack sizes");
        log = Some(mu);
    }
    Ok((log.unwrap(), lanes))
}

pub fn run(mode: &str, file: &str, paths: &[String]) -> Result<()> {
    let cold = Instant::now();
    let width = match mode {
        "prove" => 2,
        "verify" => 1,
        _ => bail!("merge prove OUTPUT PUBLIC PROOF ... or merge verify PROOF PUBLIC ..."),
    };
    ensure!(
        paths.len().is_multiple_of(width) && paths.len() <= width * MAX_CHILDREN,
        "invalid child list"
    );
    let statements = paths
        .chunks(width)
        .map(|p| Ok(bincode::deserialize(&fs::read(&p[0])?)?))
        .collect::<Result<Vec<Statement>>>()?;
    let (mu, lanes) = shape(&statements)?;
    let program = program(mu, statements.len(), lanes);
    eprintln!(
        "program={} setup_ms={:.3}",
        program.prog.len(),
        cold.elapsed().as_secs_f64() * 1000.
    );
    let mut start_job = Instant::now();
    let proof = if mode == "prove" {
        let proofs = paths
            .chunks(2)
            .map(|p| fs::read(&p[1]))
            .collect::<std::io::Result<Vec<_>>>()?;
        start_job = Instant::now();
        let start = start_job;
        let children = statements
            .par_iter()
            .zip(&proofs)
            .map(|(s, p)| child(s, p, None))
            .collect::<Result<Vec<_>>>()?;
        let prep = start.elapsed();
        let proof = merge(&program, children)?;
        eprintln!(
            "children={} mu={} prep_ms={:.3} prove_ms={:.3}",
            statements.len(),
            mu,
            prep.as_secs_f64() * 1000.,
            start.elapsed().as_secs_f64() * 1000.
        );
        proof
    } else {
        fs::read(file)?
    };
    let start = Instant::now();
    verify(&program, mu, &statements, &proof)?;
    eprintln!(
        "verified bytes={} verify_ms={:.3}",
        proof.len(),
        start.elapsed().as_secs_f64() * 1000.
    );
    if mode == "prove" {
        eprintln!(
            "merge_with_check_ms={:.3}",
            start_job.elapsed().as_secs_f64() * 1000.
        );
        fs::write(file, proof)?;
    }
    eprintln!("cold_ms={:.3}", cold.elapsed().as_secs_f64() * 1000.);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pq_statement::Batch;

    fn pair() -> Batch {
        crate::select_test_guest();
        bincode::deserialize(include_bytes!("../../../lean/tests/vectors/pair.batch")).unwrap()
    }

    #[test]
    fn merge_binds_each_reduction_point_and_opening() -> Result<()> {
        let mut batch = pair();
        batch.rows[0].stake = 5;
        batch.rows[1].stake = 1;
        let a = batch.statement().unwrap();
        let pa = super::super::prove(&batch)?;
        batch.rows[1].stake = 2;
        let b = batch.statement().unwrap();
        let pb = super::super::prove(&batch)?;
        let statements = [a.clone(), a, b];
        let (mu, lanes) = shape(&statements)?;
        let program = program(mu, statements.len(), lanes);
        let first = child(&statements[0], &pa, None)?;
        let second = child(&statements[1], &pa, None)?;
        let third = child(&statements[2], &pb, None)?;
        let point = TAG.len() + 5 + first.record.len() - mu * 24;
        let flag = point + mu * 24;
        let bytes = merge(&program, vec![first, second, third])?;
        assert_eq!(bytes[flag], 1);
        verify(&program, mu, &statements, &bytes)?;
        let mut swapped = statements.clone();
        swapped.reverse();
        assert!(verify(&program, mu, &swapped, &bytes).is_err());
        let mut changed = statements.clone();
        changed[1].context.vote.height += 1;
        assert!(verify(&program, mu, &changed, &bytes).is_err());
        for i in [
            0,
            TAG.len(),
            TAG.len() + 4,
            TAG.len() + 5,
            point - 1,
            point,
            point + 16,
            flag,
            flag + 5,
            bytes.len() - 1,
        ] {
            let mut bad = bytes.clone();
            bad[i] ^= 1;
            assert!(
                verify(&program, mu, &statements, &bad).is_err(),
                "offset {i}"
            );
        }
        for n in [0, point, flag, bytes.len() - 1] {
            assert!(verify(&program, mu, &statements, &bytes[..n]).is_err());
        }
        let mut trailing = bytes;
        trailing.push(0);
        assert!(verify(&program, mu, &statements, &trailing).is_err());
        let mut bad = pa;
        *bad.last_mut().unwrap() ^= 1;
        assert!(child(&statements[0], &bad, None).is_err());
        Ok(())
    }

    #[test]
    fn rejects_invalid_shapes_before_compiling() {
        let s = pair().statement().unwrap();
        assert!(shape(&[]).is_err());
        assert!(shape(std::slice::from_ref(&s)).is_err());
        assert!(shape(&vec![s.clone(); MAX_CHILDREN + 1]).is_err());
        let mut other = s.clone();
        other.context.bitmap.fill(0);
        assert!(shape(&[s.clone(), other.clone()]).is_err());
        other.context.seats = 1024;
        other.context.bitmap.fill(u32::MAX);
        assert!(shape(&[s, other]).is_err());
    }
}
