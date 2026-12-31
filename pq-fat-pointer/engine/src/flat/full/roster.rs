//! Every vote retains its own full 64-bit roster, distinct-finalizer check,
//! selected paths, strict quorum and input hash. The recipient reconstructs
//! the wiring from the ordered public statement alone.
use super::*;
use hash::H;
use pq_statement::compact as wire;
use std::collections::HashSet;

/// Three key words, the stake and four words of the finalizer's name.
const ROW: usize = wire::ROW / 8;
const HINT: usize = wire::HINT / 8;
const STAKE: usize = 3;
const NAME: usize = 4;
type Row<'a> = [W<'a>; ROW];

/// The circuit's copy of wiring::Path.
pub(super) struct Path<'a> {
    pub pk: [W<'a>; 3],
    pub finalizer: H<'a>,
    pub p: H<'a>,
    pub salt: H<'a>,
    pub digest: H<'a>,
    pub messages: [[W<'a>; 2]; 2],
    pub root: [W<'a>; 2],
}

pub(super) struct Input<'a> {
    pub paths: Vec<Path<'a>>,
    pub seed: H<'a>,
}

/// Little-endian binary addition. Every input is known to be a bit.
/// The total of at most 1,024 positive u64 values is less than 2^74.
fn add<'a>(b: &'a Builder, dst: &mut [W<'a>; 74], weight: W<'a>) {
    let bits = weight.bits::<64>();
    let mut carry = b.zero();
    for (i, v) in dst.iter_mut().enumerate() {
        let x = *v;
        let y = bits.get(i).copied().unwrap_or_else(|| b.zero());
        *v = x + y + carry;
        carry = carry + (x + carry) * (y + carry);
    }
    carry.is_zero();
}

fn quorum<'a>(b: &'a Builder, st: &Statement, rows: &[Row<'a>]) {
    let mut yes = [b.zero(); 74];
    let mut no = yes;
    for (i, row) in rows.iter().enumerate() {
        let weight = row[STAKE];
        weight.nonzero();
        add(
            b,
            if st.context.selected(i as u16) {
                &mut yes
            } else {
                &mut no
            },
            weight,
        );
    }
    // 3 * yes > 2 * total iff 2 * no - yes borrows past bit 74.
    let mut borrow = b.zero();
    for i in 0..75 {
        let x = if i == 0 { b.zero() } else { no[i - 1] };
        let y = if i == 74 { b.zero() } else { yes[i] };
        borrow = borrow + (b.one() + x + borrow) * (y + borrow);
    }
    borrow.equal(b.one());
}

fn projection(rows: &[Row<'_>]) -> u64 {
    let mut seen = HashSet::with_capacity(rows.len());
    // Each distinct pair excludes at most three base-field elements.
    // Exhaustion means a repeated finalizer, which fails the constraints for
    // every choice including zero. Check that case before the search.
    if rows
        .iter()
        .map(|r| std::array::from_fn::<_, 4, _>(|j| r[NAME + j].base()))
        .collect::<HashSet<_>>()
        .len()
        != rows.len()
    {
        return 0;
    }
    for z in 0..=3 * rows.len() * (rows.len() - 1) / 2 {
        seen.clear();
        if rows.iter().all(|r| {
            let v = r[NAME..]
                .iter()
                .rev()
                .fold(F64::ZERO, |p, w| p * F64(z as u64) + F64(w.base()));
            seen.insert(v.0)
        }) {
            return z as u64;
        }
    }
    unreachable!("root count for distinct finalizers")
}

fn distinct<'a>(b: &'a Builder, rows: &[Row<'a>], s: &mut Session<'_, '_>) -> Result<()> {
    if rows.len() < 2 {
        return Ok(());
    }
    // Repeated keys are allowed: each finalizer signs its own name. A
    // witness may choose any separating projection. Equal names can
    // never have different images, even with an adversarial choice.
    let z = b.word(if b.values() { projection(rows) } else { 0 });
    let keys: Vec<_> = rows
        .iter()
        .map(|r| r[NAME..].iter().rev().fold(b.zero(), |v, &w| v * z + w).pin())
        .collect();
    // Larger rosters use a switch permutation followed by a strict
    // unsigned order check. No ordering of the original roster is assumed.
    if keys.len() >= 512 {
        let sorted = merkle::permute_keys(b, &keys);
        let mut prev = sorted[0].bits::<64>();
        for &word in &sorted[1..] {
            let next = word.bits::<64>();
            let mut borrow = b.zero();
            for (&x, &y) in prev.iter().zip(&next) {
                borrow = borrow + (b.one() + x + borrow) * (y + borrow);
            }
            borrow.equal(b.one());
            prev = next;
        }
        return s.flush(b);
    }
    for (i, &key) in keys.iter().enumerate() {
        for &prev in &keys[..i] {
            (key + prev).nonzero();
        }
        if i % 256 == 255 || i + 1 == keys.len() {
            s.flush(b)?;
        }
    }
    Ok(())
}

fn digest<'a>(b: &'a Builder, rows: &[Row<'a>]) -> H<'a> {
    let mut level: Vec<_> = rows.iter().map(|&r| hash::leaf(r)).collect();
    level.resize(rows.len().next_power_of_two(), [b.zero(); 4]);
    while level.len() > 1 {
        level = level
            .chunks_exact(2)
            .map(|c| hash::node(c[0], c[1]))
            .collect();
    }
    level[0]
}

pub(super) fn counts(st: &Statement) -> Result<(usize, usize)> {
    st.context.check().map_err(anyhow::Error::msg)?;
    let n = usize::from(st.context.seats);
    let count = st
        .context
        .bitmap
        .iter()
        .map(|x| x.count_ones() as usize)
        .sum::<usize>();
    ensure!(count > 0 && count <= n, "invalid signer count");
    Ok((n, count))
}

pub(super) fn admit<'a>(
    b: &'a Builder,
    st: &Statement,
    advice: Option<&[u8]>,
    s: &mut Session<'_, '_>,
) -> Result<Input<'a>> {
    let (n, count) = counts(st)?;
    let size = n * wire::ROW + count * wire::HINT;
    ensure!(
        advice.is_none_or(|a| a.len() == size),
        "invalid prefix size"
    );
    let words: Vec<_> = (0..size / 8)
        .map(|i| {
            b.word(advice.map_or(0, |data| {
                u64::from_le_bytes(data[8 * i..8 * i + 8].try_into().unwrap())
            }))
        })
        .collect();
    let rows = words[..ROW * n].as_chunks::<ROW>().0;
    let mut hints = words[ROW * n..].as_chunks::<HINT>().0.iter();
    distinct(b, rows, s)?;
    quorum(b, st, rows);
    s.flush(b)?;
    let root = digest(b, rows);
    for (word, expected) in root.into_iter().zip(hash::constant(b, &st.roster)) {
        word.equal(expected);
    }
    s.flush(b)?;
    let seed = hash::seed(b, &wire::encode(st), &words, s)?;
    s.flush(b)?;
    let mut paths = Vec::with_capacity(count);
    for (i, row) in rows.iter().enumerate() {
        if st.context.selected(i as u16) {
            let hint = hints.next().unwrap();
            let four = |at: usize| std::array::from_fn(|j| hint[at + j]);
            let two = |at: usize| std::array::from_fn(|j| hint[at + j]);
            paths.push(Path {
                pk: *row.first_chunk().unwrap(),
                finalizer: *row.last_chunk().unwrap(),
                p: four(0),
                salt: four(4),
                digest: four(8),
                messages: [two(12), two(14)],
                root: two(16),
            });
        }
    }
    assert!(hints.next().is_none());
    Ok(Input { paths, seed })
}

#[cfg(test)]
mod tests {
    use super::*;
    use arith::Mode;
    use pq_statement::{Context, PRECOMMIT, Vote};
    use proof::{Program, prepare};
    use wire::{Member, roster_digest};

    struct Fixture {
        st: Statement,
        raw: Option<Vec<u8>>,
        seed: [u8; 32],
    }

    impl Program for Fixture {
        fn synthesize(&self, b: &Builder, s: &mut Session<'_, '_>) -> Result<()> {
            let input = admit(b, &self.st, self.raw.as_deref(), s)?;
            for (x, y) in input.seed.into_iter().zip(hash::constant(b, &self.seed)) {
                x.equal(y);
            }
            s.flush(b)
        }
    }
    fn example(n: usize) -> Fixture {
        let mut bitmap = [0u32; 32];
        let rows: Vec<_> = (0..n)
            .map(|i| {
                bitmap[i / 32] |= 1 << (i % 32);
                // Every seat holds one shared key.
                let mut finalizer = [19; 32];
                finalizer[24..].copy_from_slice(&(i as u64).to_le_bytes());
                Member {
                    key: [19; 24],
                    stake: u64::MAX - i as u64,
                    finalizer,
                }
            })
            .collect();
        let st = Statement {
            context: Context {
                seats: n as u16,
                bitmap,
                vote: Vote {
                    namespace: [3; 32],
                    tfc_hash: [17; 32],
                    height: 77,
                    round: PRECOMMIT,
                },
            },
            roster: roster_digest(&rows).unwrap(),
        };
        let mut raw = rows.into_iter().flat_map(Member::wire).collect::<Vec<_>>();
        raw.extend((0..wire::HINT * n).map(|i| (i * 113) as u8));
        let seed = proof_hash::hash(
            &proof_hash::STATEMENT,
            &[wire::encode(&st).as_slice(), &raw].concat(),
        );
        Fixture {
            st,
            raw: Some(raw),
            seed,
        }
    }

    #[test]
    fn tree_and_seed_agree_at_chunk_transitions() -> Result<()> {
        // Each seat adds 208 bytes to the statement's 238, so the input
        // passes one, two, four and 27 chunks between neighbours here.
        for n in [1, 2, 3, 4, 5, 8, 9, 18, 19, 31, 65, 131, 132] {
            let mut p = example(n);
            let size = prepare(&p, Mode::Witness)?.size;
            p.raw = None;
            assert_eq!(prepare(&p, Mode::Count)?.size, size);
        }
        Ok(())
    }

    #[test]
    fn strict_separate_quorum_and_injective_projection() -> Result<()> {
        let mut p = example(3);
        p.st.context.bitmap[0] = 3;
        let m = u64::MAX;
        for (a, c, d, valid) in [
            (m, m, m, false),
            (m, m, m - 1, true),
            (m, m - 1, m, false),
            (1, 1, 0, false),
            (1, 2, 1, true),
        ] {
            let b = Builder::new(Mode::Witness);
            let rows = [a, c, d].map(|w| [b.word(w); ROW]);
            quorum(&b, &p.st, &rows);
            assert_eq!(b.take().is_ok(), valid);
        }
        let b = Builder::new(Mode::Witness);
        let mut rows = [[b.word(1); ROW]; 3];
        rows[2][..NAME].fill(b.word(19));
        assert!(distinct(&b, &rows, &mut Session::Prepare).is_err());
        Ok(())
    }

    #[test]
    fn large_projection_permutation_includes_zero_and_non_power_lengths() -> Result<()> {
        for n in [511usize, 512, 513, 777, 1023, 1024] {
            for duplicate in [false, true] {
                let b = Builder::new(Mode::Witness);
                let mut rows: Vec<_> = (0..n)
                    .map(|i| {
                        let mut r = [b.zero(); ROW];
                        r[NAME] = b.word(((n - i - 1) as u64).wrapping_mul(0xffed_4321_affe_ba19));
                        r[STAKE] = b.word(2);
                        r
                    })
                    .collect();
                if duplicate {
                    rows[0][NAME] = rows[n - 1][NAME];
                    rows[0][STAKE] = b.word(3);
                }
                assert_eq!(
                    distinct(&b, &rows, &mut Session::Prepare).is_ok(),
                    !duplicate
                );
            }
        }
        Ok(())
    }

    #[test]
    fn private_roster_is_bound_to_public_root() -> Result<()> {
        let mut p = example(3);
        let iv = Digest([54; 32]);
        let seed = Digest([55; 32]);
        let packet = proof::prove(&p, iv, seed)?;
        p.raw = None;
        proof::verify(&p, iv, seed, &packet)?;
        p.st.roster[0] ^= 1;
        assert!(proof::verify(&p, iv, seed, &packet).is_err());
        Ok(())
    }
}
