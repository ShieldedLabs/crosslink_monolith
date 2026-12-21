//! One layer, two to eight ordered flat v5 children. The record grammar
//! has no reference flag. Every occurrence carries its own complete roster.
use super::*;
use crate::flat::v5 as flat;
use pq_statement::compact::{self as wire, ROW};

pub const TAG: &[u8; 8] = b"CLB3MR05";
pub const HEADER: usize = 12;
pub const MAX_SLOTS: usize = 5;
// The existing path accounting reserves at most 369 requests of 1,408
// bytes per child, including the unshared case. The 12-byte flat header
// must also fit if a satisfying opening is serialized as a standalone proof.
pub const MAX_REDUCTION: usize = MAX_BYTES - flat::HEADER - 519_552;
pub const MAX_ENVELOPE: usize =
    HEADER + MAX_CHILDREN * (4 + MAX_REDUCTION + 24 * MAX_SLOTS) + MAX_BYTES;

fn header(arity: usize) -> [u8; HEADER] {
    let mut out = [0; HEADER];
    out[..8].copy_from_slice(TAG);
    // Suite, profile, log inverse rate, arity. All four bytes are committed.
    out[8..].copy_from_slice(&[1, 1, flat::RATE as u8, arity as u8]);
    out
}

fn iv(arity: usize) -> Digest {
    Digest(proof_hash::label(&header(arity)))
}

fn reduce_child(st: &Statement, data: &[u8], values: Option<&[E]>) -> Result<Child> {
    let (ctx, tail) = flat::parse(st, data)?;
    let opening = reduce_stack(&ctx, tail, flat::iv(), ctx.seed)?;
    let child = finish_child(flat::RATE, data, values, opening)?;
    ensure!(child.prefix <= MAX_REDUCTION, "oversize child reduction");
    Ok(child)
}

/// Validate the same ordered public inputs on every use. Different numbers
/// of signers are allowed if the stack dimension and schedule agree.
pub struct Plan(MergePlan);

impl Plan {
    pub fn new(statements: &[Statement]) -> Result<Self> {
        let plan = MergePlan::new(statements, flat::RATE)?;
        ensure!(
            plan.batch_count <= MAX_SLOTS,
            "unsupported recursive profile"
        );
        Ok(Self(plan))
    }

    pub fn prove(
        &self,
        statements: &[Statement],
        proofs: &[impl AsRef<[u8]> + Sync],
    ) -> Result<Vec<u8>> {
        self.0.check(statements)?;
        ensure!(proofs.len() == self.0.count, "wrong proof count");
        let start = Instant::now();
        let packets: Vec<&[u8]> = proofs.iter().map(AsRef::as_ref).collect();
        let children = statements
            .par_iter()
            .zip_eq(packets.par_iter().copied())
            .map(|(st, packet)| {
                ensure!(
                    flat::verify(&wire::encode(st), packet),
                    "invalid child proof"
                );
                reduce_child(st, flat::body(packet)?, None)
            })
            .collect::<Result<Vec<_>>>()?;
        let mut cert = header(self.0.count).to_vec();
        let mut trees = Vec::new();
        let mut traces = Vec::new();
        for (child, proof) in children.into_iter().zip(packets) {
            let record = &flat::body(proof)?[..child.prefix];
            ensure!(
                child.batches.len() == self.0.batch_count,
                "wrong projection count"
            );
            cert.extend((record.len() as u32).to_le_bytes());
            cert.extend(record);
            for x in child.batches {
                cert.extend(x.to_bytes());
            }
            trees.extend(child.trees);
            traces.extend(child.traces);
        }
        let front = cert.len();
        let packet = self
            .0
            .assemble(statements, cert, trees, traces, iv(self.0.count), start)?;
        ensure!(
            packet.len() - front <= MAX_BYTES && packet.len() <= MAX_ENVELOPE,
            "oversize parent"
        );
        Ok(packet)
    }

    /// Only public statements and the parent proof. Each reduction uses
    /// the same v5 profile as its standalone child. The resulting trees are
    /// deferred obligations until the final checked opening succeeds.
    pub fn verify(&self, statements: &[Statement], packet: &[u8]) -> Result<()> {
        self.0.check(statements)?;
        ensure!(packet.len() <= MAX_ENVELOPE, "oversize envelope");
        let mut data = packet
            .strip_prefix(&header(self.0.count))
            .ok_or_else(|| anyhow!("bad v5 merge header"))?;
        let mut parts = Vec::with_capacity(self.0.count);
        for st in statements {
            let n = u32::from_le_bytes(take(&mut data, 4)?.try_into()?) as usize;
            ensure!(
                (ROW * usize::from(st.context.seats)..=MAX_REDUCTION).contains(&n),
                "bad child length"
            );
            let record = take(&mut data, n)?;
            let scalars = read_batches(&mut data, self.0.batch_count)?;
            parts.push((st, record, scalars));
        }
        ensure!(
            !data.is_empty() && data.len() <= MAX_BYTES,
            "bad parent size"
        );
        let binding = seed(flat::RATE, statements, &packet[..packet.len() - data.len()])?;
        let children = parts
            .into_par_iter()
            .map(|(st, record, scalars)| reduce_child(st, record, Some(&scalars)))
            .collect::<Result<Vec<_>>>()?;
        let ctx = forest(children.into_iter().flat_map(|c| c.trees).collect())?;
        crate::flat::verify_opening(
            reduce_stack(&ctx, data, iv(self.0.count), binding)?,
            flat::RATE,
        )
    }

    /// Compare the independent expected vote and roster at each *position*
    /// before running the same public proof verification.
    pub fn verify_for(
        &self,
        expected: &[(&[u8], bool)],
        statements: &[Statement],
        packet: &[u8],
    ) -> Result<()> {
        ensure!(
            expected.len() == self.0.count && statements.len() == self.0.count,
            "wrong context count"
        );
        for ((trusted, pin), st) in expected.iter().zip(statements) {
            ensure!(
                compact::matches_expected(trusted, *pin, &wire::encode(st)),
                "unexpected child statement"
            );
        }
        self.verify(statements, packet)
    }
}
