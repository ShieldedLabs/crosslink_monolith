//! A single proof over the WHIR openings of an ordered set of flat votes.
//! The public reductions, transcript and terminal checks run natively.
//! The parent proves the child Merkle paths and their row equations using
//! the same standard BLAKE3 circuit and WHIR backend as a flat vote.
mod tree;
pub mod v5;

use super::{Call, HashLayout, MAX_BYTES, Opening, prove_stack, reduce, reduce_stack, witness_with};
use anyhow::{Context as _, Result, anyhow, bail, ensure};
use pq_statement::Statement;
use rayon::prelude::*;
use std::{borrow::Cow, fs, io::Write, time::Instant};
use tree::{Forest, Tree};
use verifier::{Digest, E, RowChecks};

const MAX_CHILDREN: usize = 8;
const TAG: &[u8] = b"CLB3MR03";

fn domain(rate: usize) -> Digest {
    Digest(proof_hash::label(&[TAG, &[rate as u8]].concat()))
}

// Bind the entire ordered public statement and every byte of each child
// reduction, including the projected row values, before the parent commits.
fn seed(rate: usize, statements: &[Statement], records: &[u8]) -> Result<Digest> {
    let mut bytes = vec![rate as u8, statements.len() as u8];
    for s in statements {
        let encoded = bincode::serialize(s)?;
        bytes.extend((encoded.len() as u64).to_le_bytes());
        bytes.extend(encoded);
    }
    bytes.extend((records.len() as u64).to_le_bytes());
    bytes.extend_from_slice(records);
    Ok(Digest(proof_hash::hash(&proof_hash::MERGE, &bytes)))
}

struct Child {
    prefix: usize,
    batches: Vec<E>,
    trees: Vec<Tree>,
    // Retain each tree's allocation until the witness has been packed.
    traces: Vec<Vec<Call>>,
}

// With no supplied batches, verify the entire child and collect its witness.
// With supplied batches, only the public reduction runs. The caller MUST
// then verify a proof of all the returned trees against the parent seed.
fn child(rate: usize, s: &Statement, proof: &[u8], supplied: Option<&[E]>) -> Result<Child> {
    finish_child(rate, proof, supplied, reduce(s, proof, rate)?)
}

// The version-specific reader has checked the roster, hints and public
// reduction. Both formats use the same WHIR and authentication equations.
fn finish_child(
    rate: usize,
    proof: &[u8],
    supplied: Option<&[E]>,
    opening: Opening<'_, impl Fn(&[E]) -> E>,
) -> Result<Child> {
    let Opening {
        mut transcript,
        shape,
        root,
        target,
        basis,
    } = opening;
    let requests = verifier::reduce_whir_for_merge(
        &mut transcript,
        shape.mu,
        shape.n_lanes,
        rate,
        target,
        root,
        &basis,
        supplied,
    )?;
    let prefix = proof.len() - transcript.path_bytes();
    let paths = transcript.finish()?.openings;
    ensure!(
        paths.len()
            == if supplied.is_none() {
                requests.len()
            } else {
                0
            },
        "unexpected opening count"
    );
    let mut trees = Vec::new();
    let mut traces = Vec::new();
    let mut batches = Vec::new();
    for (level, request) in requests.into_iter().enumerate() {
        if let RowChecks::Batched { value, .. } = request.checks {
            batches.push(value);
        }
        let (tree, trace) = Tree::build(request, paths.get(level).map(Vec::as_slice))?;
        trees.push(tree);
        if !trace.is_empty() {
            traces.push(trace);
        }
    }
    Ok(Child {
        prefix,
        batches,
        trees,
        traces,
    })
}

fn take<'a>(data: &mut &'a [u8], size: usize) -> Result<&'a [u8]> {
    let (x, rest) = data
        .split_at_checked(size)
        .ok_or_else(|| anyhow!("short merge proof"))?;
    *data = rest;
    Ok(x)
}

fn read_batches(data: &mut &[u8], count: usize) -> Result<Vec<E>> {
    Ok(take(data, count * 24)?
        .as_chunks::<24>()
        .0
        .iter()
        .map(|cell| {
            let [a, b, c] = super::words(cell);
            E::new(a, b, c)
        })
        .collect())
}

fn forest(trees: Vec<Tree>) -> Result<Forest> {
    let forest = Forest(trees);
    ensure!(
        (1..=1 << 18).contains(&forest.active()),
        "unsupported authentication trace size"
    );
    Ok(forest)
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

/// Reuse the public dimensions across votes. Every use checks the
/// ordered statements and derives the actual authentication layout.
pub struct MergePlan {
    rate: usize,
    mu: usize,
    lanes: Option<usize>,
    count: usize,
    batch_count: usize,
}

impl MergePlan {
    pub fn new(statements: &[Statement], rate: usize) -> Result<Self> {
        super::check_rate(rate)?;
        let (mu, lanes) = shape(statements)?;
        let batch_count = verifier::derive_config(mu, rate)?.folds.len() - 1;
        Ok(Self {
            rate,
            mu,
            lanes,
            count: statements.len(),
            batch_count,
        })
    }

    pub fn for_verification(
        statements: &[Statement],
        rate: usize,
        certificate: &[u8],
    ) -> Result<Self> {
        ensure!(certificate.starts_with(TAG), "bad merge format");
        Self::new(statements, rate)
    }

    fn check(&self, statements: &[Statement]) -> Result<()> {
        ensure!(
            self.count == statements.len() && shape(statements)? == (self.mu, self.lanes),
            "statements do not match merge dimensions"
        );
        Ok(())
    }

    /// Verify the full child proofs before constructing the recursive
    /// witness. Call verify separately to check the resulting parent.
    pub fn prove(
        &self,
        statements: &[Statement],
        proofs: &[impl AsRef<[u8]> + Sync],
    ) -> Result<Vec<u8>> {
        self.check(statements)?;
        ensure!(proofs.len() == self.count, "invalid proofs for merge plan");
        let start = Instant::now();
        let children = statements
            .par_iter()
            .zip_eq(proofs)
            .map(|(s, p)| child(self.rate, s, p.as_ref(), None))
            .collect::<Result<Vec<_>>>()?;
        let mut cert = TAG.to_vec();
        let mut trees = Vec::new();
        let mut traces = Vec::new();
        let first = &proofs[0].as_ref()[..usize::from(statements[0].context.seats) * super::ROSTER];
        for (i, child) in children.into_iter().enumerate() {
            let prefix = &proofs[i].as_ref()[..child.prefix];
            let reuse = i != 0
                && usize::from(statements[i].context.seats) * super::ROSTER == first.len()
                && prefix.starts_with(first);
            let record = if reuse {
                &prefix[first.len()..]
            } else {
                prefix
            };
            cert.push(u8::from(reuse));
            cert.extend((record.len() as u32).to_le_bytes());
            cert.extend(record);
            for batch in child.batches {
                cert.extend(batch.to_bytes());
            }
            trees.extend(child.trees);
            traces.extend(child.traces);
        }
        self.assemble(statements, cert, trees, traces, domain(self.rate), start)
    }

    fn assemble(
        &self,
        statements: &[Statement],
        mut cert: Vec<u8>,
        trees: Vec<Tree>,
        traces: Vec<Vec<Call>>,
        iv: Digest,
        start: Instant,
    ) -> Result<Vec<u8>> {
        let seed = seed(self.rate, statements, &cert)?;
        let ctx = forest(trees)?;
        // Index the original calls in forest order. Moving the calls into
        // one vector per child and then into a second vector for the forest
        // would copy every authentication block twice.
        let mut calls = Vec::with_capacity(ctx.active());
        for trace in &traces {
            calls.extend(trace.iter());
        }
        ensure!(calls.len() == ctx.active(), "missing authentication calls");
        let stride = ctx.groups() << ctx.block_log();
        let stack = witness_with(ctx.active(), stride, |i| calls[i])?;
        drop(calls);
        drop(traces);
        let prep = start.elapsed();
        let (c, h, w, end) = prove_stack(
            &ctx,
            iv,
            seed,
            self.rate,
            stack,
            &mut cert,
            None,
            start,
        )?;
        eprintln!(
            "children={} mu={} calls={} prep_ms={:.3} commit_ms={:.3} hash_ms={:.3} links_ms={:.3} open_ms={:.3} auth_ms={:.3} prove_ms={:.3}",
            self.count,
            self.mu,
            ctx.active(),
            prep.as_secs_f64() * 1000.,
            (c - prep).as_secs_f64() * 1000.,
            (h - c).as_secs_f64() * 1000.,
            (w - h).as_secs_f64() * 1000.,
            (end - w).as_secs_f64() * 1000.,
            (end - prep).as_secs_f64() * 1000.,
            end.as_secs_f64() * 1000.
        );
        Ok(cert)
    }

    /// Check one parent certificate using only the ordered public statements.
    pub fn verify(&self, statements: &[Statement], certificate: &[u8]) -> Result<()> {
        self.check(statements)?;
        let mut data = certificate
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
                    Cow::Borrowed(record)
                }
                1 => {
                    let shared = first
                        .filter(|r| r.len() == size)
                        .ok_or_else(|| anyhow!("invalid roster reference"))?;
                    Cow::Owned([shared, record].concat())
                }
                _ => bail!("invalid roster encoding"),
            };
            parts.push((s, prefix, read_batches(&mut data, self.batch_count)?));
        }
        ensure!(data.len() <= MAX_BYTES, "oversize parent");
        let seed = seed(
            self.rate,
            statements,
            &certificate[..certificate.len() - data.len()],
        )?;
        let children = parts
            .into_par_iter()
            .map(|(s, p, x)| child(self.rate, s, &p, Some(&x)))
            .collect::<Result<Vec<_>>>()?;
        let ctx = forest(children.into_iter().flat_map(|c| c.trees).collect())?;
        super::verify_opening(
            reduce_stack(&ctx, data, domain(self.rate), seed)?,
            self.rate,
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
        // Reuse only the dimensions and runtime. Each parent has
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
    eprintln!("setup_ms={:.3}", cold.elapsed().as_secs_f64() * 1000.);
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
        assert!(MergePlan::for_verification(&statements, 2, b"CLWHIR01").is_err());
        assert!(MergePlan::for_verification(&statements, 1, b"CLWHIR02").is_err());
        assert!(MergePlan::for_verification(&statements, 1, &TAG[..7]).is_err());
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
        let first = child(rate, &statements[0], &pa, None)?;
        let point = TAG.len() + 5 + first.prefix;
        let flag = point + first.batches.len() * 24;
        let bytes = plan.prove(&statements, &[&pa, &pa, &pb])?;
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
