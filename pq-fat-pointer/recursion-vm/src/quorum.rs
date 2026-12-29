//! Proof that finalizers with more than two thirds of a roster's stake signed one certificate.
//!
//! The roster is a binary tree with nodes numbered as in a heap: the root is 1, and the children of
//! `i` are `2i` and `2i + 1`. One proof covers a subtree of up to eight seats and checks its
//! signatures. Others join two, four or eight proofs of equal subtrees. Only the root checks the quorum.

use super::*;
use native_blake3::Call;
use pq_statement::compact::{Batch, Member};
use pq_statement::{Context as Certificate, Statement};

/// The guest holds a stake in 52 bits. All the ZEC there will ever be is below 2^51 zatoshis.
pub const MAX_STAKE: u64 = (1 << 52) - 1;

/// Seats one proof checks the signatures of.
const LEAF_SEATS: usize = 8;

#[derive(Clone, Copy, Default)]
pub(crate) struct Node {
    pub root: Hash,
    pub bitmap: Hash,
    total: u64,
    signed: u64,
}

pub(crate) struct Tree<'a> {
    batch: &'a Batch,
    vote: Hash,
    pub(crate) nodes: Vec<Node>,
    /// The first compression of each seat's roster row.
    heads: Vec<Call>,
    /// By node, the compression that ends in its roster digest.
    calls: Vec<Call>,
}

fn dummy() -> Call {
    call([0; 8], &[], 0, 0)
}

fn call(key: [u32; 8], input: &[u8], len: u32, flags: u32) -> Call {
    let mut block = [0; 64];
    block[..input.len()].copy_from_slice(input);
    let mut row = [0; 36];
    row[..8].copy_from_slice(&key);
    row[8..24].copy_from_slice(&signature::words::<16>(&block));
    row[26] = len;
    row[27] = flags;
    let answer = native_blake3::compress(row[..28].try_into().unwrap());
    row[28..].copy_from_slice(&answer);
    row
}

fn answer(call: &Call) -> [u32; 8] {
    call[28..].try_into().unwrap()
}

fn hash_of(words: [u32; 8]) -> Hash {
    *words.map(u32::to_le_bytes).as_flattened().as_array().unwrap()
}

/// The digest of the signer bitmap over the seats of `node`, a tree of the same shape as the roster's.
fn bitmap(ctx: &Certificate, start: u16, width: u16) -> Hash {
    if width == 1 {
        return keccak256::hash(&u128::from(ctx.selected(start)).to_le_bytes());
    }
    let half = width / 2;
    keccak256::hash(&[bitmap(ctx, start, half), bitmap(ctx, start + half, half)].concat())
}

/// The certificate's cells as the guest's root node and its chain line hold them.
pub(crate) struct Root {
    pub claim: Claim,
    pub bitmap: Hash,
    pub width: usize,
}

pub(crate) fn root(st: &Statement) -> Result<Root> {
    let ctx = &st.context;
    ctx.check().map_err(anyhow::Error::msg)?;
    let seats = usize::from(ctx.seats);
    let width = seats.next_power_of_two();
    let bitmap = bitmap(ctx, 0, width as u16);
    Ok(Root {
        claim: Claim {
            kind: Kind::Quorum,
            vote: ctx.vote.identity(),
            end: width + seats,
            digest: node_digest(&st.roster, &bitmap, 1, width, 0, 0),
        },
        bitmap,
        width,
    })
}

fn node_digest(
    roster: &Hash,
    bitmap: &Hash,
    index: usize,
    width: usize,
    total: u64,
    signed: u64,
) -> Hash {
    let mut data = [*roster, *bitmap].concat();
    data.extend(cells::cell_bytes([
        cells::count(index),
        cells::count(width),
        F192::new(total, 0, 0),
        F192::new(signed, 0, 0),
    ]));
    keccak256::hash(&data)
}

/// The caller takes the vote and the roster from its own ledger. The proof says only that they were signed.
pub fn verify_quorum(st: &Statement, proof: &[u8]) -> Result<()> {
    root(st)?.claim.verify(proof)?;
    Ok(())
}

pub fn prove_quorum(batch: &Batch) -> Result<Vec<u8>> {
    let st = batch.statement().map_err(anyhow::Error::msg)?;
    let tree = Tree::new(batch)?;
    ensure!(tree.nodes[1].root == st.roster, "roster digest mismatch");
    tree.prove(1)
}

impl<'a> Tree<'a> {
    pub(crate) fn new(batch: &'a Batch) -> Result<Self> {
        let ctx = &batch.context;
        ctx.check().map_err(anyhow::Error::msg)?;
        let seats = usize::from(ctx.seats);
        ensure!(batch.rows.len() == seats, "roster length mismatch");
        let width = seats.next_power_of_two();
        let mut tree = Tree {
            batch,
            vote: ctx.vote.identity(),
            nodes: vec![Node::default(); 2 * width],
            heads: vec![dummy(); width],
            calls: vec![dummy(); 2 * width],
        };
        let (leaf_key, node_key) = (roster_key("leaf"), roster_key("node"));
        for seat in 0..width {
            let at = width + seat;
            let selected = ctx.selected(seat as u16);
            tree.nodes[at].bitmap = keccak256::hash(&u128::from(selected).to_le_bytes());
            let Some(row) = batch.rows.get(seat) else {
                continue;
            };
            let member: Member = row.member().map_err(anyhow::Error::msg)?;
            ensure!(
                (1..=MAX_STAKE).contains(&member.stake),
                "stake out of range"
            );
            ensure!(
                selected == row.signature.is_some(),
                "signature bitmap mismatch"
            );
            let wire = member.wire();
            // DERIVE_KEY_MATERIAL with CHUNK_START, then with CHUNK_END and ROOT.
            let head = call(leaf_key, &wire[..64], 64, 65);
            let last = call(answer(&head), &wire[64..], 24, 74);
            tree.heads[seat] = head;
            tree.calls[at] = last;
            tree.nodes[at].root = hash_of(answer(&last));
            tree.nodes[at].total = member.stake;
            tree.nodes[at].signed = if selected { member.stake } else { 0 };
        }
        for at in (1..width).rev() {
            let (a, b) = (tree.nodes[2 * at], tree.nodes[2 * at + 1]);
            // All four flags of a one-block input: 1 + 2 + 8 + 64.
            tree.calls[at] = call(node_key, &[a.root, b.root].concat(), 64, 75);
            tree.nodes[at] = Node {
                root: hash_of(answer(&tree.calls[at])),
                bitmap: keccak256::hash(&[a.bitmap, b.bitmap].concat()),
                total: a.total + b.total,
                signed: a.signed + b.signed,
            };
        }
        Ok(tree)
    }

    pub(crate) fn seats(&self) -> usize {
        self.nodes.len() / 2
    }

    /// Seats under a node.
    pub(crate) fn width(&self, index: usize) -> usize {
        self.seats() >> index.ilog2()
    }

    pub(crate) fn claim(&self, index: usize) -> Claim {
        let n = &self.nodes[index];
        let [total, signed] = if index == 1 {
            [0, 0]
        } else {
            [n.total, n.signed]
        };
        let width = self.width(index);
        Claim {
            kind: Kind::Quorum,
            vote: self.vote,
            end: self.seats() + self.batch.rows.len(),
            digest: node_digest(&n.root, &n.bitmap, index, width, total, signed),
        }
    }

    pub(crate) fn prove(&self, index: usize) -> Result<Vec<u8>> {
        if self.width(index) <= LEAF_SEATS {
            return self.leaf(index)?.prove();
        }
        let fan = self.fan(index);
        let children = (0..fan)
            .map(|i| {
                let child = fan * index + i;
                self.claim(child).verify(&self.prove(child)?)
            })
            .collect::<Result<_>>()?;
        self.join(index, children)?.prove()
    }

    /// Proofs the node at `index` joins.
    fn fan(&self, index: usize) -> usize {
        (self.width(index) / LEAF_SEATS).clamp(2, 8)
    }

    fn start(&self, index: usize) -> Hints {
        let mut h = Hints::default();
        h.cells("index", vec![cells::count(index)]);
        h.cells("width", vec![cells::count(self.width(index))]);
        if index == 1 {
            h.push("slack", [self.slack()]);
        }
        h
    }

    /// How far the signed stake is past the quorum. It wraps around short of one, and the guest refuses it.
    fn slack(&self) -> u64 {
        let n = &self.nodes[1];
        (3 * n.signed).wrapping_sub(2 * n.total + 1)
    }

    /// The digits of the weights a node's `certify` reads after its caller's own.
    fn certify(&self, h: &mut Hints, index: usize) {
        if index == 1 {
            let n = &self.nodes[1];
            for v in [n.total, n.signed, self.slack()] {
                h.digits("weight", &v.to_le_bytes());
            }
        }
    }

    /// Check the signatures of the seats under a node.
    pub(crate) fn leaf(&self, index: usize) -> Result<Job> {
        let width = self.width(index);
        ensure!(width <= LEAF_SEATS, "too many seats for one proof");
        let mut h = self.start(index);
        let first = index * width - self.seats();
        let mut rows = Vec::with_capacity(width * (signature::CALLS + 3));
        for seat in first..first + width {
            let selected = self.batch.context.selected(seat as u16);
            h.push("selected", [u64::from(selected)]);
            let Some(row) = self.batch.rows.get(seat) else {
                h.push("stake", [0]);
                rows.resize(rows.len() + signature::CALLS, dummy());
                continue;
            };
            let member = row.member().map_err(anyhow::Error::msg)?;
            h.push("stake", [member.stake]);
            h.push("stake_bits", (0..52).map(|b| (member.stake >> b) & 1));
            h.cells("pk", cells::pack_bytes(&member.key));
            h.cells("finalizer", cells::pack_bytes(&member.finalizer));
            match &row.signature {
                Some(sig) => rows.extend(signature::trace(
                    &mut h,
                    &self.vote,
                    &member.finalizer,
                    &member.key,
                    sig,
                )?),
                // A seat that did not sign looks nothing up.
                None => rows.resize(rows.len() + signature::CALLS, dummy()),
            }
        }
        let n = &self.nodes[index];
        h.push("totals", [n.total, n.signed]);
        for v in [n.total, n.signed] {
            h.digits("weight", &v.to_le_bytes());
        }
        self.certify(&mut h, index);

        let mut tail = vec![dummy()];
        for level in 0..=width.ilog2() {
            let at = index << level;
            tail.extend_from_slice(&self.calls[at..at + (1 << level)]);
        }
        tail.extend_from_slice(&self.heads[first..first + width]);
        compressions(&mut h, rows, &tail)?;
        Ok(Job {
            claim: self.claim(index),
            hints: h,
            children: vec![],
        })
    }

    /// Join the proofs of equal subtrees that together make up a node, in the order of their seats.
    pub(crate) fn join(&self, index: usize, children: Vec<Child>) -> Result<Job> {
        let mut h = self.start(index);
        let fan = children.len();
        ensure!(matches!(fan, 2 | 4 | 8), "a node joins 2, 4 or 8 proofs");
        h.cells("unit", vec![cells::count(self.width(index) / fan)]);
        for level in 0..fan.ilog2() {
            for at in index << level..(index + 1) << level {
                self.branch(&mut h, at);
            }
        }
        Ok(Job {
            claim: self.claim(index),
            hints: h,
            children,
        })
    }

    fn branch(&self, h: &mut Hints, index: usize) {
        let (a, b) = (&self.nodes[2 * index], &self.nodes[2 * index + 1]);
        let n = &self.nodes[index];
        h.cells("half", vec![cells::count(self.width(index) / 2)]);
        let call = &self.calls[index];
        h.push("roots", call[8..24].iter().map(|&w| w.into()));
        roster_witness(h, call);
        h.cells(
            "bitmaps",
            [a.bitmap, b.bitmap]
                .iter()
                .flat_map(hash_to_scalars)
                .collect(),
        );
        let counts = [a.total, b.total, a.signed, b.signed, n.total, n.signed];
        h.push("counts", counts);
        for i in [0, 1, 4, 2, 3, 5] {
            h.digits("weight", &counts[i].to_le_bytes());
        }
        self.certify(h, index);
    }
}

/// Every compression a leaf looks up, as the guest hashes and folds them: the 561 of each seat by
/// columns, then the roster's by rows.
fn compressions(h: &mut Hints, mut rows: Vec<Call>, tail: &[Call]) -> Result<()> {
    /// Rows of one column in each record the guest hashes.
    const CHUNK: usize = 17;
    const _: () = assert!(CHUNK * 33 == signature::CALLS);
    let seats = rows.len() / signature::CALLS;
    let mut hashes = Vec::new();
    let mut emit = |bytes: &[u8]| {
        hashes.extend_from_slice(&keccak256::hash(bytes));
        h.cells("record", cells::pack_bytes(bytes));
    };
    let bytes = |words: &[u32]| words.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>();
    for seat in rows.as_chunks::<{ signature::CALLS }>().0 {
        let columns: Vec<u8> = (0..9)
            .flat_map(|col| seat.iter().flat_map(move |row| &row[4 * col..4 * col + 4]))
            .flat_map(|x| x.to_le_bytes())
            .collect();
        for record in columns.as_chunks::<{ CHUNK * 144 }>().0 {
            emit(record);
        }
    }
    emit(&bytes(tail.as_flattened()));
    rows.extend_from_slice(tail);
    let (mut stream, paths) = native_blake3::batch_witness(&rows, keccak256::hash(&hashes))?;
    // The folded columns, then the opening, as `batch_verify` reads them.
    let cap = 11904 + child::STREAM_CAP;
    ensure!(
        stream.len() <= cap,
        "the BLAKE3 proof exceeds the guest's stream"
    );
    stream.resize(cap, F192::ZERO);
    h.cells("packed", stream);
    let mu = 18 + seats.ilog2() as usize;
    let (config, _, depth) =
        child::whir_levels(mu, placeholders::LOG_INV_RATE).context("no opening of this size")?;
    h.extend(child::merkle_hints(config.queries, &depth, 0, &paths));
    Ok(())
}

/// The bytes and carries of one compression, in the order `b3` in guest/roster.py checks them.
fn roster_witness(h: &mut Hints, call: &Call) {
    fn word(h: &mut Hints, x: u32) {
        h.digits("bytes", &x.to_le_bytes());
    }
    fn add(h: &mut Hints, a: u32, b: u32, c: u32) -> u32 {
        let sum = u64::from(a) + u64::from(b) + u64::from(c);
        word(h, sum as u32);
        h.digits("carry", &[(sum >> 32) as u8]);
        sum as u32
    }
    fn rotate(h: &mut Hints, x: u32, r: u32) -> u32 {
        word(h, x.rotate_right(r));
        x.rotate_right(r)
    }
    let mut s = [0; 16];
    s[..8].copy_from_slice(&call[..8]);
    s[8..12].copy_from_slice(&BLAKE3_IV[..4]);
    s[12..].copy_from_slice(&call[24..28]);
    let mut block: [u32; 16] = call[8..24].try_into().unwrap();
    for i in 0..16 {
        word(h, s[i]);
        word(h, block[i]);
    }
    for _ in 0..7 {
        for pass in 0..2 {
            for a in 0..4 {
                let b = 4 + (a + pass) % 4;
                let c = 8 + (a + pass * 2) % 4;
                let d = 12 + (a + pass * 3) % 4;
                for (x, r, q) in [(0, 16, 12), (1, 8, 7)] {
                    s[a] = add(h, s[a], s[b], block[pass * 8 + a * 2 + x]);
                    s[d] = rotate(h, s[d] ^ s[a], r);
                    s[c] = add(h, s[c], s[d], 0);
                    s[b] = rotate(h, s[b] ^ s[c], q);
                }
            }
        }
        block = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8].map(|i| block[i]);
    }
    debug_assert!((0..8).all(|i| s[i] ^ s[i + 8] == call[28 + i]));
}
