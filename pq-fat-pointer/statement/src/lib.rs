//! Native reference predicate. The journal model is for differential tests.
//! Production of proofs and recursive verification live in the lean crate.
#![forbid(unsafe_code)]
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub mod compact;

pub type Hash = [u8; 32];
pub type Image = [u32; 8];
pub const MAX: u16 = 1024;
pub const PRECOMMIT: u32 = 1 << 31;
type Check<T> = Result<T, &'static str>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vote {
    pub namespace: Hash,
    pub tfc_hash: Hash,
    pub height: u64,
    /// Encoded round with the precommit bit set.
    pub round: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Context {
    pub vote: Vote,
    pub seats: u16,
    pub bitmap: [u32; 32],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Statement {
    pub context: Context,
    pub roster: Hash,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seat {
    pub key: Vec<u8>,
    pub stake: u32,
    pub signature: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Batch {
    pub context: Context,
    pub rows: Vec<Seat>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    pub start: u16,
    pub width: u16,
    pub root: Hash,
    pub total: u64,
    pub signed: u64,
}

/// Distinct encodings prevent passing an interior proof off as a certificate.
/// All levels bind the same image ID, checked at the root by the external verifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Journal {
    Partial(Image, Context, Node),
    Certificate(Image, Statement),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Task {
    Leaf {
        start: u16,
        width: u16,
        rows: Vec<Seat>,
    },
    Merge(Vec<Node>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub image: Image,
    pub context: Context,
    pub task: Task,
}

pub fn seat_weight(stake: u32, selected: bool, valid: bool) -> Option<u64> {
    (stake > 0 && (!selected || valid)).then_some(if selected { u64::from(stake) } else { 0 })
}

pub fn quorum(signed: u64, total: u64) -> bool {
    signed <= total && 3 * u128::from(signed) > 2 * u128::from(total)
}

pub fn siblings(left: u16, right: u16, width: u16) -> bool {
    width.is_power_of_two()
        && width <= MAX / 2
        && left <= MAX - 2 * width
        && left.is_multiple_of(2 * width)
        && right == left + width
}

fn derive(context: &str, parts: &[&[u8]]) -> Hash {
    let mut h = blake3::Hasher::new_derive_key(context);
    for part in parts {
        h.update(part);
    }
    *h.finalize().as_bytes()
}

impl Vote {
    pub fn identity(&self) -> Hash {
        derive(
            "crosslink_zkp_epoch 2026-12-18 identity v1",
            &[
                &self.namespace,
                &self.tfc_hash,
                &self.height.to_le_bytes(),
                &self.round.to_le_bytes(),
            ],
        )
    }

    /// The message of the historical u32 batches, which names no finalizer.
    pub fn message(&self, key: &[u8; pq_blincs::PK_BYTES]) -> Hash {
        *blake3::keyed_hash(&self.identity(), key).as_bytes()
    }

    /// A finalizer signs its own name, so one signature is one finalizer's
    /// vote even where two finalizers registered the same key. BLINCS hashes
    /// the message under the public key, so the message leaves the key out.
    pub fn finalizer_message(&self, finalizer: &[u8; 32]) -> Hash {
        *blake3::keyed_hash(&self.identity(), finalizer).as_bytes()
    }
}

impl Context {
    pub fn selected(&self, i: u16) -> bool {
        i < MAX && (self.bitmap[usize::from(i / 32)] >> (i % 32)) & 1 == 1
    }

    pub fn check(&self) -> Check<()> {
        let full = usize::from(self.seats / 32);
        if !(1..=MAX).contains(&self.seats)
            || (full < self.bitmap.len()
                && (self.bitmap[full] >> (self.seats % 32) != 0
                    || self.bitmap[full + 1..].iter().any(|&word| word != 0)))
        {
            return Err("invalid roster length or high bitmap bits");
        }
        if self.vote.round & PRECOMMIT == 0 || self.vote.height == 0 {
            return Err("expected a non-genesis precommit");
        }
        Ok(())
    }
}

fn leaf_hash(row: &Seat) -> Check<Hash> {
    if row.key.len() != pq_blincs::PK_BYTES || row.stake == 0 {
        return Err("bad roster entry");
    }
    Ok(derive(
        "crosslink_zkp_epoch 2026-12-18 roster leaf v1",
        &[&row.key, &u64::from(row.stake).to_le_bytes()],
    ))
}

fn parent(left: &Hash, right: &Hash) -> Hash {
    derive(
        "crosslink_zkp_epoch 2026-12-18 roster node v1",
        &[left, right],
    )
}

impl Batch {
    /// The verifier must pin this ordered roster (or obtain its commitment from consensus).
    /// Key uniqueness belongs to roster admission. Proofs enforce uniqueness of seat indices.
    pub fn statement(&self) -> Check<Statement> {
        self.context.check()?;
        if self.rows.len() != usize::from(self.context.seats) {
            return Err("roster length mismatch");
        }
        let mut seen = BTreeSet::new();
        let mut level = Vec::with_capacity(self.rows.len().next_power_of_two());
        for row in &self.rows {
            if !seen.insert(&row.key) {
                return Err("duplicate roster key");
            }
            level.push(leaf_hash(row)?);
        }
        level.resize(self.rows.len().next_power_of_two(), [0; 32]);
        while level.len() > 1 {
            level = level
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| parent(&p[0], &p[1]))
                .collect();
        }
        Ok(Statement {
            context: self.context.clone(),
            roster: level[0],
        })
    }

    pub fn leaf(&self, start: u16, width: u16) -> Check<Task> {
        self.context.check()?;
        if self.rows.len() != usize::from(self.context.seats) {
            return Err("roster length mismatch");
        }
        let count = range(&self.context, start, width)?;
        let offset = usize::from(start.min(self.context.seats));
        Ok(Task::Leaf {
            start,
            width,
            rows: self.rows[offset..offset + count].to_vec(),
        })
    }
}

fn range(context: &Context, start: u16, width: u16) -> Check<usize> {
    if !width.is_power_of_two()
        || width > MAX
        || !start.is_multiple_of(width)
        || u32::from(start) + u32::from(width) > u32::from(context.seats.next_power_of_two())
    {
        return Err("out-of-tree or unaligned range");
    }
    Ok(usize::from(context.seats.saturating_sub(start).min(width)))
}

pub fn fold(mut nodes: Vec<Node>) -> Check<Node> {
    if !nodes.len().is_power_of_two() || nodes.len() > usize::from(MAX) {
        return Err("invalid fan-in");
    }
    while nodes.len() > 1 {
        let mut next = Vec::with_capacity(nodes.len() / 2);
        for pair in nodes.as_chunks::<2>().0 {
            let (a, b) = (&pair[0], &pair[1]);
            if a.width != b.width || !siblings(a.start, b.start, a.width) {
                return Err("children must be ordered disjoint siblings");
            }
            next.push(Node {
                start: a.start,
                width: a.width * 2,
                root: parent(&a.root, &b.root),
                total: a.total + b.total,
                signed: a.signed + b.signed,
            });
        }
        nodes = next;
    }
    Ok(nodes.pop().unwrap())
}

pub fn leaf(context: &Context, start: u16, width: u16, rows: &[Seat]) -> Check<Node> {
    if range(context, start, width)? != rows.len() {
        return Err("missing or extra seats");
    }
    let identity = context.vote.identity();
    let mut nodes = Vec::with_capacity(usize::from(width));
    for i in 0..width {
        let index = start + i;
        let mut node = Node {
            start: index,
            width: 1,
            root: [0; 32],
            signed: 0,
            total: 0,
        };
        if let Some(row) = rows.get(usize::from(i)) {
            node.root = leaf_hash(row)?;
            node.total = u64::from(row.stake);
            let selected = context.selected(index);
            if selected != row.signature.is_some() {
                return Err("signature bitmap mismatch");
            }
            let valid = if let Some(bytes) = &row.signature {
                let sig = bytes
                    .as_slice()
                    .try_into()
                    .map_err(|_| "wrong signature length")?;
                let pk = row
                    .key
                    .as_slice()
                    .try_into()
                    .map_err(|_| "wrong public key length")?;
                pq_blincs::verify(pk, blake3::keyed_hash(&identity, pk).as_bytes(), sig)
            } else {
                false
            };
            node.signed = seat_weight(row.stake, selected, valid).ok_or("invalid BLINCS vote")?;
        }
        nodes.push(node);
    }
    fold(nodes)
}

impl Request {
    /// The caller supplies the child authentication oracle. A successful native
    /// evaluation by itself never constitutes a proof.
    pub fn evaluate(&self, mut authenticate: impl FnMut(&Journal) -> Check<()>) -> Check<Journal> {
        self.context.check()?;
        let node = match &self.task {
            Task::Leaf { start, width, rows } => leaf(&self.context, *start, *width, rows)?,
            Task::Merge(nodes) => {
                if nodes.len() < 2 || nodes.len() > usize::from(MAX) {
                    return Err("invalid merge");
                }
                for child in nodes {
                    let count = range(&self.context, child.start, child.width)?;
                    if child.signed > child.total
                        || child.total > count as u64 * u64::from(u32::MAX)
                    {
                        return Err("stake out of range");
                    }
                    authenticate(&Journal::Partial(
                        self.image,
                        self.context.clone(),
                        child.clone(),
                    ))?;
                }
                fold(nodes.clone())?
            }
        };
        if node.start == 0 && node.width == self.context.seats.next_power_of_two() {
            if !quorum(node.signed, node.total) {
                return Err("insufficient stake");
            }
            Ok(Journal::Certificate(
                self.image,
                Statement {
                    context: self.context.clone(),
                    roster: node.root,
                },
            ))
        } else {
            Ok(Journal::Partial(self.image, self.context.clone(), node))
        }
    }
}
