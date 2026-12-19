//! Each row holds 18 little-endian 64-bit words. Once the message digest
//! and three WOTS messages are fixed, all cross-call wiring is linear.
//! Signature nodes are existential inputs. Every other input word is a
//! constant or a copy of an earlier output. The final root is public.
use super::*;
use primitives::field::F64;

pub const CALLS: usize = 561;
pub const IO: usize = 18;
pub type Row = [F; IO];

#[derive(Clone, Copy)]
pub struct Path {
    pub pk: [u64; 6],
    pub digest: [u64; 4],
    pub messages: [[u64; 2]; 3],
}

struct Builder<'a> {
    rows: &'a mut [Row],
    random: &'a [F],
    columns: &'a Row,
    constant: F,
    next: usize,
    key: [u64; 4],
}

impl Builder<'_> {
    fn fix(&mut self, i: usize, j: usize, value: u64) {
        let w = self.random[i] * self.columns[j];
        self.rows[i][j] += w;
        if value != 0 {
            self.constant += w.mul_base(F64(value));
        }
    }
    fn copy(&mut self, i: usize, j: usize, source: usize, n: usize) {
        for k in 0..n {
            let w = self.random[i] * self.columns[j + k];
            self.rows[i][j + k] += w;
            self.rows[source][14 + k] += w;
        }
    }
    fn call(&mut self, counter: u64, len: usize) -> usize {
        let i = self.next;
        self.next += 1;
        if i != 2 {
            for j in 0..4 {
                self.fix(i, j, self.key[j]);
            }
        }
        for j in 4 + len / 8..12 {
            self.fix(i, j, 0);
        }
        self.fix(i, 12, counter);
        self.fix(i, 13, len as u64 | (27 << 32));
        i
    }
    fn path(
        &mut self,
        mut prev: usize,
        mut index: u64,
        base: u64,
        shift: u32,
        height: u32,
    ) -> usize {
        for h in 1..=height {
            let side = (index & 1) as usize;
            index >>= 1;
            let i = self.call(base | (u64::from(h) << shift) | index, 32);
            self.copy(i, 4 + 2 * side, prev, 2);
            prev = i;
        }
        prev
    }
    fn quad(&mut self, nodes: &mut [Option<usize>], base: u64, shift: u32) -> usize {
        let mut n = nodes.len();
        let mut level = 0u64;
        while n > 1 {
            for j in 0..n / 4 {
                let i = self.call(base | (level << shift) | j as u64, 64);
                for k in 0..4 {
                    if let Some(prev) = nodes[4 * j + k] {
                        self.copy(i, 4 + 2 * k, prev, 2);
                    }
                }
                nodes[j] = Some(i);
            }
            n /= 4;
            level += 1;
        }
        nodes[0].unwrap()
    }
    fn signature(&mut self, p: &Path) {
        let msg = self.call(0, 48);
        for (j, &v) in p.pk.iter().enumerate() {
            self.fix(msg, 4 + j, v);
        }
        self.key = p.pk[..4].try_into().unwrap();
        let salt = self.call(1 << 54, 32);
        let inner = self.call(0, 32);
        self.copy(inner, 0, salt, 4);
        self.copy(inner, 4, msg, 4);
        let digest = self.call(2 << 54, 32);
        self.copy(digest, 4, inner, 4);
        for (j, &v) in p.digest.iter().enumerate() {
            self.fix(digest, 14 + j, v);
        }
        let ht = ((p.digest[2] >> 48) | (p.digest[3] << 16)) & ((1 << 30) - 1);
        let mut roots = [None; 16];
        for (t, r) in roots.iter_mut().enumerate() {
            let pos = t * 11;
            let window = p.digest[pos / 64] as u128 | ((p.digest[pos / 64 + 1] as u128) << 64);
            let index = ((window >> (pos % 64)) & 2047) as u64;
            let at = self.call((5 << 54) | (ht << 15) | ((t as u64) << 11) | index, 16);
            *r = Some(self.path(
                at,
                index,
                (6 << 54) | (ht << 19) | ((t as u64) << 15),
                11,
                11,
            ));
        }
        let mut node = self.quad(&mut roots, (7 << 54) | (ht << 4), 2);
        let mut rem = ht;
        for (level, height) in [8, 8, 14].into_iter().enumerate() {
            let [a, b] = p.messages[level];
            self.fix(node, 14, a);
            self.fix(node, 15, b);
            let digits = crosslink_lean::wots_digits(u128::from(a) | (u128::from(b) << 64));
            let leaf = rem & ((1 << height) - 1);
            rem >>= height;
            let l = level as u64;
            let base = (9 << 54) | (l << 44) | (rem << 22) | (leaf << 8);
            let mut heads = [None; 64];
            for (c, d) in digits.into_iter().enumerate() {
                for step in 4 - u64::from(d)..4 {
                    let i = self.call(base | ((c as u64) << 2) | step, 16);
                    if let Some(prev) = heads[c] {
                        self.copy(i, 4, prev, 2);
                    }
                    heads[c] = Some(i);
                }
            }
            node = self.quad(
                &mut heads,
                (10 << 54) | (l << 42) | (rem << 20) | (leaf << 6),
                4,
            );
            node = self.path(node, leaf, (11 << 54) | (l << 40) | (rem << 18), 14, height);
        }
        self.fix(node, 14, p.pk[4]);
        self.fix(node, 15, p.pk[5]);
        assert_eq!(self.next, CALLS);
    }
}

pub fn build(dst: &mut [Row], random: &[F], columns: &Row, key: [u64; 4], p: &Path) -> F {
    let mut b = Builder {
        rows: dst,
        random,
        columns,
        key,
        constant: F::ZERO,
        next: 0,
    };
    b.signature(p);
    b.constant
}
