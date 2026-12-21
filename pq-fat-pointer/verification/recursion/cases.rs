//! Compiled only in a disposable copy as a child of the production tree
//! module. The official Lean driver consumes the public frames, including
//! the exact byte string observed at the Rust seed call, and tree cases.
use super::*;
use crate::flat::{self, recursion as rec};
use pq_blincs::FixtureKey;
use pq_statement::{Batch, Context, PRECOMMIT, Seat, Statement, Vote};
use std::{fmt::Display, fs, io::Write, path::Path};
use verifier::E;

fn csv<T: Display>(values: impl IntoIterator<Item = T>) -> String {
    values
        .into_iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

fn fixture(n: u16, height: u64) -> Batch {
    let vote = Vote {
        namespace: [9; 32],
        tfc_hash: [42; 32],
        height,
        round: PRECOMMIT | 2,
    };
    let mut context = Context {
        seats: n,
        vote,
        bitmap: [0; 32],
    };
    for i in 0..n {
        context.bitmap[usize::from(i / 32)] |= 1 << (i % 32);
    }
    let rows = (0..n)
        .into_par_iter()
        .map(|i| {
            // Public deterministic test keys, never used outside the fixture.
            let mut seed = [0x7a; 32];
            seed[..2].copy_from_slice(&i.to_le_bytes());
            let key = FixtureKey::new(seed);
            let pk = key.public();
            Seat {
                key: pk.to_vec(),
                stake: u32::from(n - i),
                signature: Some(key.sign(&vote.message(&pk)).to_vec()),
            }
        })
        .collect();
    Batch { context, rows }
}

struct Checked {
    s: Statement,
    proof: Vec<u8>,
    prefix: usize,
    batches: Vec<u8>,
    calls: usize,
}

// Parent bodies use the same WHIR wire format. The parent requests here
// are derived after ordinary verification to test their openings separately.
// No third layer of proofs is generated.
#[allow(clippy::too_many_arguments)]
fn dump(
    out: &Path,
    name: &str,
    rate: usize,
    shape: (usize, usize),
    level: usize,
    levels: usize,
    a: &Tree,
    paths: &[MerklePath],
    trace: &[Call],
    logs: &mut fs::File,
) -> Result<usize> {
    let q = &a.request;
    assert_eq!(q.positions.len(), paths.len());
    assert_eq!(a.len(), trace.len());
    assert_eq!(output(trace.last().unwrap()), proof_hash::words(&q.root.0));
    let width = q.word_weights.len();
    let blocks = width / 8 - a.skip;
    let absent = a.nodes.iter().flatten().filter(|c| c.is_none()).count();
    let suffix = 8 * q.row_words * (a.leaf_calls / blocks) + 32 * absent;
    let mut file = fs::File::create(out.join(format!("{name}-{level}.paths")))?;
    file.write_all(&q.root.0)?;
    for (i, path) in paths.iter().enumerate() {
        assert_eq!(q.positions[i], path.leaf_index);
        assert_eq!(path.siblings.len(), q.depth);
        assert_eq!(path.leaf.len(), width);
        for word in &path.leaf {
            file.write_all(&word.to_bytes())?;
        }
        for sibling in &path.siblings {
            file.write_all(sibling)?;
        }
    }
    let mut tape = fs::File::create(out.join(format!("{name}-{level}.calls")))?;
    for call in trace {
        for word in call {
            tape.write_all(&word.to_le_bytes())?;
        }
    }
    let mut checks = fs::File::create(out.join(format!("{name}-{level}.checks")))?;
    for weight in &q.word_weights {
        checks.write_all(&weight.to_bytes())?;
    }
    match &q.checks {
        RowChecks::Batched { weights, value } => {
            assert_ne!(level + 1, levels);
            assert_eq!(weights.len(), q.positions.len());
            for weight in weights {
                checks.write_all(&weight.to_bytes())?;
            }
            checks.write_all(&value.to_bytes())?;
        }
        RowChecks::Individual(expected) => {
            assert_eq!(level + 1, levels);
            assert_eq!(expected.len(), q.positions.len());
            for value in expected {
                checks.write_all(&value.to_bytes())?;
            }
        }
    }
    let links = a.nodes.iter().flatten().map(|x| x.map_or(0, |i| i + 1));
    writeln!(
        logs,
        "{name}\t{rate}\t{}\t{}\t{level}\t{}\t{width}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        shape.0,
        shape.1,
        q.depth,
        q.row_words,
        a.skip,
        a.leaf_calls,
        a.nodes.len(),
        csv(&q.positions),
        csv(&a.starts),
        csv(links)
    )?;
    Ok(suffix)
}

fn inspect(
    out: &Path,
    name: &str,
    rate: usize,
    s: Statement,
    proof: Vec<u8>,
    logs: &mut fs::File,
) -> Result<Checked> {
    flat::verify_at(&s, &proof, rate)?;
    fs::write(out.join(format!("{name}.flat")), &proof)?;
    fs::write(
        out.join(format!("{name}.statement")),
        bincode::serialize(&s)?,
    )?;
    let full = rec::child(rate, &s, &proof, None)?;
    let exposed = &proof[..full.prefix];
    let partial = rec::child(rate, &s, exposed, Some(&full.batches))?;
    assert_eq!(partial.prefix, full.prefix);
    assert!(partial.traces.is_empty());
    assert_eq!(partial.batches, full.batches);
    assert_eq!(partial.trees.len(), full.trees.len());
    let flat::Opening {
        mut transcript,
        shape,
        root,
        target,
        basis,
    } = flat::reduce(&s, &proof, rate)?;
    let requests = verifier::reduce_whir_for_merge(
        &mut transcript,
        shape.mu,
        shape.n_lanes,
        rate,
        target,
        root,
        &basis,
        None,
    )?;
    let paths = transcript.finish()?.openings;
    assert_eq!(requests.len(), full.trees.len());
    assert_eq!(paths.len(), requests.len());
    assert_eq!(full.traces.len(), requests.len());
    let mut calls = 0;
    let mut suffix = 0;
    for (level, q) in requests.iter().enumerate() {
        let a = &full.trees[level];
        let b = &partial.trees[level];
        assert_eq!(q, &a.request);
        assert_eq!(a.request, b.request);
        assert_eq!(a.starts, b.starts);
        assert_eq!(a.nodes, b.nodes);
        assert_eq!(a.leaf_key, b.leaf_key);
        assert_eq!(a.skip, b.skip);
        assert_eq!(a.leaf_calls, b.leaf_calls);
        if let RowChecks::Batched { value, .. } = &q.checks {
            assert_eq!(*value, full.batches[level]);
        }
        calls += a.len();
        suffix += dump(
            out,
            name,
            rate,
            (shape.mu, shape.n_lanes),
            level,
            requests.len(),
            a,
            &paths[level],
            &full.traces[level],
            logs,
        )?;
    }
    assert_eq!(full.prefix + suffix, proof.len());
    let batches = full.batches.into_iter().flat_map(E::to_bytes).collect();
    Ok(Checked {
        s,
        proof,
        prefix: full.prefix,
        batches,
        calls,
    })
}

fn parent(
    out: &Path,
    name: &str,
    rate: usize,
    children: &[&Checked],
    manifest: &mut fs::File,
    bodies: &mut fs::File,
) -> Result<()> {
    let ss: Vec<_> = children.iter().map(|c| c.s.clone()).collect();
    let proofs: Vec<_> = children.iter().map(|c| c.proof.as_slice()).collect();
    let plan = rec::MergePlan::new(&ss, rate)?;
    let cert = plan.prove(&ss, &proofs)?;
    let verifier = rec::MergePlan::for_verification(&ss, rate, &cert)?;
    verifier.verify(&ss, &cert)?;
    let dir = out.join(name);
    fs::create_dir(&dir)?;
    fs::rename(std::env::var_os("REC_SEED").unwrap(), dir.join("seed"))?;
    fs::write(dir.join("certificate"), &cert)?;
    fs::write(
        dir.join("public"),
        ss.iter()
            .flat_map(|s| bincode::serialize(s).unwrap())
            .collect::<Vec<_>>(),
    )?;
    let first = &children[0].proof[..52 * ss[0].context.seats as usize];
    let mut cursor = rec::TAG.len();
    let mut flags = vec![];
    for (i, c) in children.iter().enumerate() {
        let prefix = &c.proof[..c.prefix];
        fs::write(dir.join(format!("{i}.prefix")), prefix)?;
        fs::write(dir.join(format!("{i}.slots")), &c.batches)?;
        let shared =
            i != 0 && first.len() == 52 * ss[i].context.seats as usize && prefix.starts_with(first);
        flags.push(u8::from(shared));
        assert_eq!(cert[cursor], u8::from(shared));
        cursor += 5 + c.prefix - if shared { first.len() } else { 0 } + c.batches.len();
    }
    let body = &cert[cursor..];
    fs::write(dir.join("body"), body)?;
    let mut trees = Vec::new();
    for c in children {
        let mut bytes = c.batches.as_slice();
        let batches = rec::read_batches(&mut bytes, plan.batch_count)?;
        assert!(bytes.is_empty());
        let child = rec::child(rate, &c.s, &c.proof[..c.prefix], Some(&batches))?;
        trees.extend(child.trees);
    }
    let ctx = rec::forest(trees)?;
    let coeffs = vec![F::ZERO; ctx.randoms()];
    let (_, _, segments) = ctx.segments(&coeffs);
    let mut segs = fs::File::create(dir.join("segments.tsv"))?;
    for (offset, tree, weights) in segments {
        writeln!(segs, "{offset}\t{}\t{}", tree.len(), weights.len())?;
    }
    let seed = rec::seed(rate, &ss, &cert[..cursor])?;
    let observed = std::env::var_os("REC_SEED").unwrap();
    assert_eq!(fs::read(&observed)?, fs::read(dir.join("seed"))?);
    let flat::Opening {
        mut transcript,
        shape,
        root,
        target,
        basis,
    } = flat::reduce_stack(&ctx, body, rec::domain(rate), seed)?;
    let requests = verifier::reduce_whir_for_merge(
        &mut transcript,
        shape.mu,
        shape.n_lanes,
        rate,
        target,
        root,
        &basis,
        None,
    )?;
    let n = body.len() - transcript.path_bytes();
    let paths = transcript.finish()?.openings;
    assert_eq!(paths.len(), requests.len());
    fs::write(dir.join("front"), &body[..n])?;
    let mut suffix = 0;
    for (level, request) in requests.into_iter().enumerate() {
        let (tree, trace) = Tree::build(request, Some(&paths[level]))?;
        suffix += dump(
            out,
            &format!("p{name}"),
            rate,
            (shape.mu, shape.n_lanes),
            level,
            paths.len(),
            &tree,
            &paths[level],
            &trace,
            bodies,
        )?;
    }
    assert_eq!(n + suffix, body.len());
    writeln!(
        manifest,
        "{name}\t{rate}\t{}\t{}\t{}\t{}\t{}",
        ss.len(),
        plan.mu,
        plan.batch_count,
        csv(flags),
        children.iter().map(|c| c.calls).sum::<usize>()
    )?;
    Ok(())
}

#[test]
fn compare_v3() -> Result<()> {
    crate::select_test_guest();
    let root = std::env::var_os("REC_CASES").unwrap();
    let out = Path::new(&root);
    fs::create_dir(out)?;
    let mut geometry = fs::File::create(out.join("shapes.tsv"))?;
    for n in 1..=1024 {
        let s = flat::stack_shape(n * flat::CALLS);
        writeln!(geometry, "{n}\t{}\t{}", s.mu, s.n_lanes)?;
    }
    let mut profiles = fs::File::create(out.join("profiles.tsv"))?;
    for rate in 1..=4 {
        for mu in 16..=30 {
            let cfg = verifier::derive_config(mu, rate)?;
            writeln!(
                profiles,
                "{rate}\t{mu}\t{}\t{}\t{}",
                csv(&cfg.folds),
                csv(&cfg.log_inv_rates),
                csv(cfg.queries)
            )?;
        }
    }
    let mut manifest = fs::File::create(out.join("parents.tsv"))?;
    let mut trees = fs::File::create(out.join("trees.tsv"))?;
    let mut bodies = fs::File::create(out.join("bodies.tsv"))?;
    let small = fixture(4, 10);
    let other = fixture(6, 11);
    for rate in 1..=4 {
        let a = inspect(
            out,
            &format!("a{rate}"),
            rate,
            small.statement().unwrap(),
            flat::prove_at(&small, rate)?,
            &mut trees,
        )?;
        let b = inspect(
            out,
            &format!("b{rate}"),
            rate,
            other.statement().unwrap(),
            flat::prove_at(&other, rate)?,
            &mut trees,
        )?;
        for n in 2..=if rate == 1 { 8 } else { 2 } {
            let cs: Vec<_> = (0..n).map(|i| if i % 2 == 0 { &a } else { &b }).collect();
            parent(
                out,
                &format!("m{rate}x{n}"),
                rate,
                &cs,
                &mut manifest,
                &mut bodies,
            )?;
        }
    }
    let previous: Statement = bincode::deserialize(include_bytes!(
        "../../../../lean/tests/vectors/packed-1024.public"
    ))?;
    assert_eq!(previous.context.bitmap, [u32::MAX; 32]);
    let a = inspect(
        out,
        "full0",
        1,
        previous,
        include_bytes!("../../../tests/vectors/flat-1024.proof").to_vec(),
        &mut trees,
    )?;
    let fresh = fixture(1024, a.s.context.vote.height + 1);
    let b = inspect(
        out,
        "full1",
        1,
        fresh.statement().unwrap(),
        flat::prove_at(&fresh, 1)?,
        &mut trees,
    )?;
    assert_ne!(a.s.context.vote.height, b.s.context.vote.height);
    parent(out, "full", 1, &[&a, &b], &mut manifest, &mut bodies)?;
    Ok(())
}
