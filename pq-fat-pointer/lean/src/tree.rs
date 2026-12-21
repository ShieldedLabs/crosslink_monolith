use super::*;
use pq_statement::{Batch, Context, Node, Statement, fold, leaf, quorum};
use std::fs;
use std::path::Path;

pub(super) fn words<const N: usize>(bytes: &[u8]) -> [u32; N] {
    std::array::from_fn(|i| u32::from_le_bytes(bytes[4 * i..][..4].try_into().unwrap()))
}

const IV: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];
pub(crate) fn context_key(tag: &str) -> [u32; 8] {
    let mut block = [0; 64];
    block[..tag.len()].copy_from_slice(tag.as_bytes());
    compress::b3::<true>(
        &mut Hints::default(),
        IV,
        words(&block),
        0,
        tag.len() as u32,
        43,
    )
}
fn roster(h: &mut Hints, tag: &str, block: [u32; 16], n: u32, root: Hash) {
    let key = context_key(&format!("crosslink_zkp_epoch 2026-12-18 roster {tag} v1"));
    assert_eq!(
        compress::b3::<true>(h, key, block, 0, n, 75),
        words::<8>(&root)
    );
}

fn bitmap(ctx: &Context, start: u16, width: u16) -> Hash {
    if width == 1 {
        return keccak256::hash(&u128::from(ctx.selected(start)).to_le_bytes());
    }
    let half = width / 2;
    keccak256::hash(&[bitmap(ctx, start, half), bitmap(ctx, start + half, half)].concat())
}
fn end(ctx: &Context) -> usize {
    usize::from(ctx.seats.next_power_of_two() + ctx.seats)
}
fn index(ctx: &Context, node: &Node) -> usize {
    usize::from((ctx.seats.next_power_of_two() + node.start) / node.width)
}

pub(crate) fn claim(ctx: &Context, node: &Node) -> Claim {
    let i = index(ctx, node);
    let totals = if i == 1 {
        [0, 0]
    } else {
        [node.total, node.signed]
    };
    let mut preimage = node.root.to_vec();
    preimage.extend(bitmap(ctx, node.start, node.width));
    preimage.extend(cells::cell_bytes([
        cells::count(i),
        cells::count(node.width.into()),
        F192::new(totals[0], 0, 0),
        F192::new(totals[1], 0, 0),
    ]));
    Claim {
        end: end(ctx),
        identity: ctx.vote.identity(),
        kind: 2,
        digest: keccak256::hash(&preimage),
    }
}

/// Only the public vote, ordered roster commitment and bitmap are needed.
/// The caller must supply the expected roster and vote from consensus.
pub fn verify(statement: &Statement, proof: &[u8]) -> Result<()> {
    let ctx = &statement.context;
    ctx.check().map_err(anyhow::Error::msg)?;
    let root = Node {
        start: 0,
        width: ctx.seats.next_power_of_two(),
        root: statement.roster,
        total: 0,
        signed: 0,
    };
    claim(ctx, &root).verify(proof)?;
    Ok(())
}

pub(super) fn weight(h: &mut Hints, v: u64) {
    if packed::active() {
        h.cells(
            "weight",
            v.to_le_bytes()[..6]
                .iter()
                .map(|&b| cells::count(usize::from(b)))
                .collect(),
        );
    } else {
        h.push("weight", (0..44).map(|i| v >> i & 1));
    }
}
pub(super) fn finish(h: &mut Hints, ctx: &Context, node: &Node) -> Result<()> {
    let i = index(ctx, node);
    h.cells("index", vec![cells::count(i)]);
    h.cells("width", vec![cells::count(node.width.into())]);
    if i == 1 {
        ensure!(quorum(node.signed, node.total), "insufficient stake");
        let slack = 3 * node.signed - 2 * node.total - 1;
        h.push("slack", [slack]);
        for v in [node.total, node.signed, slack] {
            weight(h, v);
        }
    }
    Ok(())
}
pub(crate) fn subtree(batch: &Batch, start: u16, width: u16) -> Result<Node> {
    let (start_at, end) = (usize::from(start), usize::from(start) + usize::from(width));
    let rows = &batch.rows[start_at.min(batch.rows.len())..end.min(batch.rows.len())];
    leaf(&batch.context, start, width, rows).map_err(anyhow::Error::msg)
}
type Groups = Vec<(Claim, Vec<calls::Call>)>;
pub(crate) fn signed_seat(batch: &Batch, start: u16) -> Result<(Job, Groups)> {
    let ctx = &batch.context;
    let node = subtree(batch, start, 1)?;
    let mut h = Hints::default();
    let mut groups = vec![];
    h.push("stake", [node.total]);
    h.push("selected", [u64::from(ctx.selected(start))]);
    if let Some(row) = batch.rows.get(usize::from(start)) {
        let pk = words::<12>(&row.key);
        h.push("pk", pk.map(u64::from));
        let mut block = [0; 16];
        block[..12].copy_from_slice(&pk);
        block[12] = row.stake;
        roster(&mut h, "leaf", block, 56, node.root);
        if let Some(sig) = &row.signature {
            let identity = ctx.vote.identity();
            let id = words::<8>(&identity);
            h.push("vote", id.map(u64::from));
            for w in id {
                compress::check_word(&mut h, w);
            }
            let root = blincs::verify_blincs(&mut h, pk, id, sig);
            ensure!(root == pk[8..], "BLINCS witness mismatch");
            if !packed::active() {
                groups = calls::groups(&mut h, identity, end(ctx));
            }
        }
    }
    finish(&mut h, ctx, &node)?;
    Ok((
        Job {
            claim: claim(ctx, &node),
            hints: h,
            children: vec![],
        },
        groups,
    ))
}
pub(crate) fn parent(ctx: &Context, left: Node, right: Node, proofs: [Vec<u8>; 2]) -> Result<Job> {
    let mut job = branch(ctx, &left, &right)?;
    job.children = [&left, &right]
        .into_iter()
        .zip(proofs)
        .map(|(c, p)| (claim(ctx, c), p))
        .collect();
    Ok(job)
}

pub(super) fn branch(ctx: &Context, left: &Node, right: &Node) -> Result<Job> {
    let node = fold(vec![left.clone(), right.clone()]).map_err(anyhow::Error::msg)?;
    let mut h = Hints::default();
    h.cells("half", vec![cells::count(left.width.into())]);
    let roots = words::<16>(&[left.root, right.root].concat());
    h.push("roots", roots.map(u64::from));
    roster(&mut h, "node", roots, 64, node.root);
    let children = [left, right];
    h.cells(
        "bitmaps",
        children
            .iter()
            .flat_map(|c| hash_to_scalars(&bitmap(ctx, c.start, c.width)))
            .collect(),
    );
    let counts = [
        left.total,
        right.total,
        left.signed,
        right.signed,
        node.total,
        node.signed,
    ];
    h.push("counts", counts);
    for i in [0, 1, 4, 2, 3, 5] {
        weight(&mut h, counts[i]);
    }
    finish(&mut h, ctx, &node)?;
    Ok(Job {
        claim: claim(ctx, &node),
        hints: h,
        children: vec![],
    })
}

/// Generate one independent compression proof for distribution across workers.
pub fn group(batch: &Batch, start: u16, number: usize) -> Result<Vec<u8>> {
    batch.statement().map_err(anyhow::Error::msg)?;
    ensure!(!packed::active(), "packed mode uses subtree workers");
    let (_, groups) = signed_seat(batch, start)?;
    let (claim, calls) = groups.get(number).ok_or_else(|| anyhow!("no such group"))?;
    calls::job(*claim, calls).run(false)
}

/// Produce the node at (start,width). A worker can either compute its
/// descendants locally or read their proofs from a shared directory.
pub fn prove(batch: &Batch, start: u16, width: u16, input: Option<&Path>) -> Result<Vec<u8>> {
    batch.statement().map_err(anyhow::Error::msg)?;
    let node = subtree(batch, start, width)?;
    ensure!(
        index(&batch.context, &node) != 1 || quorum(node.signed, node.total),
        "insufficient stake"
    );
    if packed::active() {
        return packed::build(batch, start, width, input);
    }
    build(batch, start, width, input)
}
fn build(batch: &Batch, start: u16, width: u16, input: Option<&Path>) -> Result<Vec<u8>> {
    if width == 1 {
        let (mut job, groups) = signed_seat(batch, start)?;
        for (i, (claim, calls)) in groups.into_iter().enumerate() {
            let proof = match input {
                Some(dir) => fs::read(dir.join(format!("group-{start}-{i}")))?,
                None => calls::job(claim, &calls).run(false)?,
            };
            job.children.push((claim, proof));
        }
        return job.run(false);
    }
    let half = width / 2;
    let child = |s| match input {
        Some(dir) => Ok(fs::read(dir.join(format!("node-{s}-{half}")))?),
        None => build(batch, s, half, None),
    };
    let job = parent(
        &batch.context,
        subtree(batch, start, half)?,
        subtree(batch, start + half, half)?,
        [child(start)?, child(start + half)?],
    )?;
    job.run(false)
}
