//! One leanVM proof for an ordered set of flat WHIR openings.
//! The public reductions and terminal basis evaluations stay native.
use super::{MAX_BYTES, Opening, reduce};
use anyhow::{Context as _, Result, anyhow, bail, ensure};
use fiat_shamir_prover::merkle::hash_to_scalars;
use isa::Program;
use lean_vm_core::cpu::{from_scalar, prove, public_input_bytes};
use pq_statement::Statement;
use primitives::field::{F192 as F, g_pow};
use rayon::prelude::*;
use std::{cell::RefCell, fs, io::Write, time::Instant};
use verifier::E;

const STREAM: usize = 512;
const MAX_CHILDREN: usize = 8;
const OLD_TAG: &[u8] = b"CLWHIR01";
const TAG: &[u8] = b"CLWHIR02";
type Hints = Vec<(&'static str, Vec<F>)>;

fn program(rate: usize, mu: usize, n: usize, lanes: Option<usize>, legacy: bool) -> Program {
    let mut map = crosslink_lean::opening_constants_for(rate);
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
        if legacy {
            // Rebuild the original paired-row bytecode for CLWHIR01 verification.
            for call in [
                "level0_row(eqw, query, folds,",
                "level0_rows(eqw, query_a, query_b, folds,",
            ] {
                let dispatch =
                    format!("match(log(zeros), range(0, ZERO_LANES_CAP), lambda z: {call} z))");
                assert_eq!(whir.matches(&dispatch).count(), 1);
                let pinned = format!(
                    "match(log(zeros / GEN ** {zeros}), range(0, 1), lambda z: {call} z + {zeros}))"
                );
                whir = whir.replace(&dispatch, &pinned);
            }
        } else {
            let original = "    opening_queries(cap * GEN ** (2 ** (cap_depth + 1)), flags * GEN ** (2 ** cap_depth), eqw, queries, tabs, n_iters_g, odd_g, GEN ** (n_queries - 1), zeros, base, folds, leaf_cells, depth - cap_depth)";
            let flat = format!(
                "    if const(base == 1):\n        flat_open(cap * GEN ** (2 ** (cap_depth + 1)), flags * GEN ** (2 ** cap_depth), eqw, queries, tabs, n_queries, folds, depth - cap_depth, {zeros})\n    else:\n    {original}"
            );
            assert_eq!(whir.matches(original).count(), 1);
            whir = whir.replace(original, &flat);
            whir.push_str(include_str!("../../guest/open_groups.py"));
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

fn boundary_bytes(header: &[F], target: E, weight: E, point: &[E]) -> Vec<u8> {
    let mut bytes: Vec<u8> = header
        .iter()
        .flat_map(|x| [x.c0, x.c1])
        .flat_map(u64::to_le_bytes)
        .collect();
    bytes.extend(encode(&[target, weight]));
    bytes.extend(encode(point));
    bytes.resize(bytes.len().next_multiple_of(16), 0);
    bytes
}

// With no supplied point, verify the entire child and collect the witness.
// With a point, only rebuild the public input. The caller MUST then verify
// the parent under the expected program, number and order of statements.
fn child(rate: usize, s: &Statement, proof: &[u8], supplied: Option<&[u8]>) -> Result<Child> {
    let Opening {
        mut transcript,
        shape,
        root,
        target,
        basis,
    } = reduce(s, proof, rate)?;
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
    let (point, weight) = if let Some(bytes) = supplied {
        ensure!(
            remaining == 0 && bytes.len() == mu * 24,
            "invalid reduction or point length"
        );
        let point = bytes
            .as_chunks::<24>()
            .0
            .iter()
            .map(|chunk| {
                let [a, b, c] = super::words(chunk);
                E::new(a, b, c)
            })
            .collect::<Vec<_>>();
        let weight = basis(&point);
        (point, weight)
    } else {
        let cut = proof.len() - remaining;
        let offset = transcript.scalars_read();
        let terminal = RefCell::new(None);
        verifier::verify_whir(
            &mut transcript,
            mu,
            shape.n_lanes,
            rate,
            target,
            root,
            &|x| {
                let weight = basis(x);
                terminal.replace(Some((x.to_vec(), weight)));
                weight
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
        hints.extend(crosslink_lean::opening_witness(
            rate,
            mu,
            shape.n_lanes,
            &read,
        ));
        let (point, weight) = terminal
            .into_inner()
            .ok_or_else(|| anyhow!("missing terminal check"))?;
        ensure!(point.len() == mu, "missing terminal point");
        record.extend(&proof[..cut]);
        record.extend(encode(&point));
        (point, weight)
    };
    let bytes = boundary_bytes(&header, target, weight, &point);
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

fn verify(
    rate: usize,
    program: &Program,
    mu: usize,
    statements: &[Statement],
    bytes: &[u8],
    tag: &[u8],
) -> Result<()> {
    let mut data = bytes
        .strip_prefix(tag)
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
        .map(|(s, p, x)| child(rate, s, &p, Some(x)))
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

/// Reuse the guest across votes with the same dimensions. Every use
/// checks the new statements against the compiled shape.
pub struct MergePlan {
    guest: Program,
    rate: usize,
    mu: usize,
    lanes: Option<usize>,
    count: usize,
    legacy: bool,
}

impl MergePlan {
    /// Compile once, before the child proofs arrive.
    pub fn new(statements: &[Statement], rate: usize) -> Result<Self> {
        Self::compile(statements, rate, false)
    }

    /// Also supports the original CLWHIR01 guest, at rate one only.
    pub fn for_verification(
        statements: &[Statement],
        rate: usize,
        certificate: &[u8],
    ) -> Result<Self> {
        let legacy = certificate.starts_with(OLD_TAG);
        ensure!(legacy || certificate.starts_with(TAG), "bad merge format");
        Self::compile(statements, rate, legacy)
    }

    fn compile(statements: &[Statement], rate: usize, legacy: bool) -> Result<Self> {
        super::check_rate(rate)?;
        ensure!(!legacy || rate == 1, "unexpected legacy rate");
        let (mu, lanes) = shape(statements)?;
        let count = statements.len();
        crosslink_lean::use_batch()?;
        let guest = program(rate, mu, count, lanes, legacy);
        Ok(Self {
            guest,
            rate,
            mu,
            lanes,
            count,
            legacy,
        })
    }

    fn check(&self, statements: &[Statement]) -> Result<()> {
        ensure!(
            self.count == statements.len() && shape(statements)? == (self.mu, self.lanes),
            "statements do not match compiled merge dimensions"
        );
        Ok(())
    }

    /// Build a certificate from already-proved flat votes. Checks the child
    /// proofs before proving. Call verify to self-check.
    pub fn prove(
        &self,
        statements: &[Statement],
        proofs: &[impl AsRef<[u8]> + Sync],
    ) -> Result<Vec<u8>> {
        self.check(statements)?;
        ensure!(
            !self.legacy && proofs.len() == self.count,
            "invalid proofs for merge plan"
        );
        let start = Instant::now();
        let children = statements
            .par_iter()
            .zip(proofs)
            .map(|(s, p)| child(self.rate, s, p.as_ref(), None))
            .collect::<Result<Vec<_>>>()?;
        let prep = start.elapsed();
        let proof = merge(&self.guest, children)?;
        eprintln!(
            "children={} mu={} prep_ms={:.3} prove_ms={:.3}",
            self.count,
            self.mu,
            prep.as_secs_f64() * 1000.,
            start.elapsed().as_secs_f64() * 1000.
        );
        Ok(proof)
    }

    /// Check the certificate against the ordered public statements alone.
    pub fn verify(&self, statements: &[Statement], certificate: &[u8]) -> Result<()> {
        self.check(statements)?;
        verify(
            self.rate,
            &self.guest,
            self.mu,
            statements,
            certificate,
            if self.legacy { OLD_TAG } else { TAG },
        )
    }
}

pub fn run(rate: usize, mode: &str, file: &str, paths: &[String]) -> Result<()> {
    let cold = Instant::now();
    let mut compiled = None;
    if mode == "prove-many" {
        let arity = file.parse::<usize>().context("expected merge arity")?;
        ensure!(
            (2..=MAX_CHILDREN).contains(&arity),
            "expected 2 to 8 children"
        );
        let width = 1 + 2 * arity;
        ensure!(
            !paths.is_empty() && paths.len().is_multiple_of(width),
            "each job needs one output followed by {arity} public/proof pairs"
        );
        // Only the fixed guest and runtime stay resident. Each parent has
        // its own ordered statements, checked children and fresh transcript.
        for (i, job) in paths.chunks_exact(width).enumerate() {
            let start = Instant::now();
            run_job(rate, mode, &job[0], &job[1..], &mut compiled)
                .with_context(|| format!("merge job {}", i + 1))?;
            eprintln!(
                "job={} job_ms={:.3}",
                i + 1,
                start.elapsed().as_secs_f64() * 1000.
            );
        }
    } else {
        run_job(rate, mode, file, paths, &mut compiled)?;
    }
    eprintln!("cold_ms={:.3}", cold.elapsed().as_secs_f64() * 1000.);
    Ok(())
}

fn run_job(
    rate: usize,
    mode: &str,
    file: &str,
    paths: &[String],
    compiled: &mut Option<MergePlan>,
) -> Result<()> {
    use bincode::Options;
    let cold = Instant::now();
    let width = match mode {
        "prove" | "prove-many" => 2,
        "verify" => 1,
        _ => bail!(
            "merge prove OUTPUT PUBLIC PROOF ..., merge prove-many ARITY OUTPUT PUBLIC PROOF ... or merge verify PROOF PUBLIC ..."
        ),
    };
    ensure!(
        paths.len().is_multiple_of(width) && paths.len() <= width * MAX_CHILDREN,
        "invalid child list"
    );
    let statements = paths
        .chunks(width)
        .map(|p| {
            Ok(bincode::DefaultOptions::new()
                .with_fixint_encoding()
                .reject_trailing_bytes()
                .deserialize(&fs::read(&p[0])?)?)
        })
        .collect::<Result<Vec<Statement>>>()?;
    let certificate = if mode == "verify" {
        Some(fs::read(file)?)
    } else {
        None
    };
    let plan = match compiled {
        Some(plan) => plan,
        None => compiled.insert(match &certificate {
            Some(proof) => MergePlan::for_verification(&statements, rate, proof)?,
            None => MergePlan::new(&statements, rate)?,
        }),
    };
    eprintln!(
        "program={} setup_ms={:.3}",
        plan.guest.prog.len(),
        cold.elapsed().as_secs_f64() * 1000.
    );
    let mut start_job = None;
    let proof = if let Some(proof) = certificate {
        proof
    } else {
        let proofs = paths
            .chunks(2)
            .map(|p| fs::read(&p[1]))
            .collect::<std::io::Result<Vec<_>>>()?;
        start_job = Some(Instant::now());
        plan.prove(&statements, &proofs)?
    };
    let start = Instant::now();
    plan.verify(&statements, &proof)?;
    eprintln!(
        "verified bytes={} verify_ms={:.3}",
        proof.len(),
        start.elapsed().as_secs_f64() * 1000.
    );
    if let Some(job) = start_job {
        eprintln!(
            "merge_with_check_ms={:.3}",
            job.elapsed().as_secs_f64() * 1000.
        );
        if mode == "prove-many" {
            fs::File::create_new(file)?.write_all(&proof)?;
        } else {
            fs::write(file, proof)?;
        }
    }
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
    fn boundary_agrees_with_lean() {
        let limb = |i: u64| (i + 1).wrapping_mul(0x9e3779b97f4a7c15);
        let cell = |i| F::new(limb(i), limb(i + 1), 0);
        let word = |i| E::new(limb(i), limb(i + 1), limb(i + 2));
        let header = [
            cell(0),
            cell(2),
            F::new(limb(4), 0, 0),
            cell(5),
            cell(7),
            cell(9),
            cell(11),
            F::new(limb(13), 0, 0),
        ];
        for line in include_str!("../../../formal/encoding.tsv").lines() {
            let (n, bytes) = line.split_once('\t').unwrap();
            let point: Vec<_> = (0..n.parse::<u64>().unwrap())
                .map(|i| word(20 + 3 * i))
                .collect();
            let guest: Vec<u8> = bytes.split(',').map(|v| v.parse().unwrap()).collect();
            assert_eq!(boundary_bytes(&header, word(14), word(17), &point), guest);
        }
    }

    #[test]
    fn unranking_agrees_with_lean() {
        for line in include_str!("../../../formal/unrank.tsv").lines() {
            let (x, expected) = line.split_once('\t').unwrap();
            let actual = crosslink_lean::wots_digits(x.parse().unwrap());
            assert_eq!(actual.map(|d| b'0' + d), expected.as_bytes(), "digest {x}");
        }
    }

    #[test]
    fn merge_plan_profiles_and_reuse() -> Result<()> {
        let mut a = pair();
        let mut b = pair();
        a.rows[1].stake = 1;
        b.rows[1].stake = 2;
        let statements = [a.statement().unwrap(), b.statement().unwrap()];
        let mut reversed = statements.clone();
        reversed.reverse();
        let mut previous: Option<(Vec<u8>, Vec<u8>)> = None;
        for rate in 1..=4 {
            let plan = MergePlan::new(&statements, rate)?;
            let proofs = [
                super::super::prove_at(&a, rate)?,
                super::super::prove_at(&b, rate)?,
            ];
            let cert = plan.prove(&statements, &proofs)?;
            assert!(cert.starts_with(TAG));
            plan.verify(&statements, &cert)?;
            let verifier = MergePlan::for_verification(&statements, rate, &cert)?;
            verifier.verify(&statements, &cert)?;
            assert!(verifier.verify(&reversed, &cert).is_err());
            assert!(plan.prove(&reversed, &proofs).is_err());
            if let Some((other_child, other_cert)) = previous {
                let mixed = [&proofs[0], &other_child];
                assert!(plan.prove(&statements, &mixed).is_err());
                assert!(verifier.verify(&statements, &other_cert).is_err());
            }
            if rate == 1 {
                // Reuse both compiled plans with a different ordered set of inputs.
                let swapped = plan.prove(&reversed, &[&proofs[1], &proofs[0]])?;
                verifier.verify(&reversed, &swapped)?;
                assert!(verifier.verify(&statements, &swapped).is_err());
                assert!(plan.prove(&statements, &proofs[..1]).is_err());
                assert!(plan.prove(&statements[..1], &proofs).is_err());
                assert!(verifier.verify(&statements[..1], &cert).is_err());
                let mut changed = statements.clone();
                for s in &mut changed {
                    s.context.bitmap[0] = 1;
                }
                assert_ne!(shape(&changed)?, shape(&statements)?);
                assert!(plan.prove(&changed, &proofs).is_err());
                assert!(verifier.verify(&changed, &cert).is_err());
                let mut corrupted = cert.clone();
                *corrupted.last_mut().unwrap() ^= 1;
                assert!(verifier.verify(&statements, &corrupted).is_err());
            }
            let [_, second] = proofs;
            previous = Some((second, cert));
        }
        Ok(())
    }

    #[test]
    fn merge_plan_rejects_invalid_profiles_and_formats() {
        let s = pair().statement().unwrap();
        let statements = [s.clone(), s];
        for rate in [0, 5, usize::MAX] {
            assert!(MergePlan::new(&statements, rate).is_err());
            assert!(MergePlan::for_verification(&statements, rate, TAG).is_err());
        }
        assert!(MergePlan::for_verification(&statements, 2, OLD_TAG).is_err());
        assert!(MergePlan::for_verification(&statements, 1, b"CLWHIR03").is_err());
        assert!(MergePlan::for_verification(&statements, 1, &TAG[..7]).is_err());
    }

    #[test]
    fn merge_plan_legacy_verification_only() -> Result<()> {
        let a = pair();
        let s = a.statement().unwrap();
        let statements = [s.clone(), s];
        let p = super::super::prove_at(&a, 1)?;
        let legacy = MergePlan::for_verification(&statements, 1, OLD_TAG)?;
        assert!(legacy.prove(&statements, &[&p, &p]).is_err());
        // Exercise the paired-row program without storing a large legacy fixture.
        let children = statements
            .iter()
            .map(|s| child(1, s, &p, None))
            .collect::<Result<Vec<_>>>()?;
        let mut cert = merge(&legacy.guest, children)?;
        cert[..TAG.len()].copy_from_slice(OLD_TAG);
        legacy.verify(&statements, &cert)?;
        let current = MergePlan::new(&statements, 1)?;
        assert!(current.verify(&statements, &cert).is_err());
        cert[..TAG.len()].copy_from_slice(TAG);
        assert!(legacy.verify(&statements, &cert).is_err());
        assert!(current.verify(&statements, &cert).is_err());
        Ok(())
    }

    #[test]
    fn merge_binds_each_reduction_point_and_opening() -> Result<()> {
        let rate = 1;
        let mut batch = pair();
        batch.rows[0].stake = 5;
        batch.rows[1].stake = 1;
        let a = batch.statement().unwrap();
        let pa = super::super::prove(&batch)?;
        batch.rows[1].stake = 2;
        let b = batch.statement().unwrap();
        let pb = super::super::prove(&batch)?;
        let statements = [a.clone(), a, b];
        let plan = MergePlan::new(&statements, rate)?;
        let mu = plan.mu;
        let first = child(rate, &statements[0], &pa, None)?;
        let second = child(rate, &statements[1], &pa, None)?;
        let third = child(rate, &statements[2], &pb, None)?;
        let point = TAG.len() + 5 + first.record.len() - mu * 24;
        let flag = point + mu * 24;
        let bytes = merge(&plan.guest, vec![first, second, third])?;
        assert_eq!(bytes[flag], 1);
        plan.verify(&statements, &bytes)?;
        let mut swapped = statements.clone();
        swapped.reverse();
        assert!(plan.verify(&swapped, &bytes).is_err());
        let mut changed = statements.clone();
        changed[1].context.vote.height += 1;
        assert!(plan.verify(&changed, &bytes).is_err());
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
            assert!(plan.verify(&statements, &bad).is_err(), "offset {i}");
        }
        for n in [0, point, flag, bytes.len() - 1] {
            assert!(plan.verify(&statements, &bytes[..n]).is_err());
        }
        let mut trailing = bytes;
        trailing.push(0);
        assert!(plan.verify(&statements, &trailing).is_err());
        let mut bad = pa;
        *bad.last_mut().unwrap() ^= 1;
        assert!(child(rate, &statements[0], &bad, None).is_err());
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
