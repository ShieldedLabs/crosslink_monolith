//! A single BLAKE3 compression over an already padded block.
//!
//! Words 0..36 contain the eight chaining words, sixteen message words,
//! counter halves, block length, flags, and eight claimed output words.
//! Each addition then contributes one word of carry-out bits. All words
//! are little-endian, with bit zero first. Unused witness bits are zero
//! on construction and no constraint reads them.

use primitives::field::F192;

const IV: [u32; 4] = [0x6a09_e667, 0xbb67_ae85, 0x3c6e_f372, 0xa54f_f53a];
const PERM: [usize; 16] = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8];
pub(crate) const ADDS: usize = 7 * 8 * 6;
const IO_BITS: usize = 36 * 32;
pub const TRIPLES: usize = ADDS * 32 + 256;

/// Each constraint checks x * y + z = 0 in characteristic two.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Triple<T = F192> {
    pub x: T,
    pub y: T,
    pub z: T,
}

// Use exactly the same addition order for concrete and linear evaluations.
trait Execution {
    type Word;
    fn add(&mut self, x: &Self::Word, y: &Self::Word) -> Self::Word;
    fn mix(&mut self, x: &Self::Word, y: &Self::Word, rotate: u32) -> Self::Word;
}

fn rounds<E: Execution>(exec: &mut E, s: &mut [E::Word; 16], m: [E::Word; 16]) {
    // A dense word is 32 extension-field elements (768 bytes). Keep the
    // message in place and permute only references between rounds.
    let mut m = m.each_ref();
    for _ in 0..7 {
        for pass in 0..2 {
            for a in 0..4 {
                let b = 4 + (a + pass) % 4;
                let c = 8 + (a + 2 * pass) % 4;
                let d = 12 + (a + 3 * pass) % 4;
                let i = 8 * pass + 2 * a;
                for (word, rd, rb) in [(m[i], 16, 12), (m[i + 1], 8, 7)] {
                    let ab = exec.add(&s[a], &s[b]);
                    s[a] = exec.add(&ab, word);
                    s[d] = exec.mix(&s[d], &s[a], rd);
                    s[c] = exec.add(&s[c], &s[d]);
                    s[b] = exec.mix(&s[b], &s[c], rb);
                }
            }
        }
        m = PERM.map(|i| m[i]);
    }
}

struct Trace<const N: usize> {
    carries: [[u32; N]; ADDS],
    word: usize,
}

impl<const N: usize> Execution for Trace<N> {
    type Word = [u32; N];

    #[inline]
    fn add(&mut self, x: &Self::Word, y: &Self::Word) -> Self::Word {
        let sum = core::array::from_fn(|i| x[i].wrapping_add(y[i]));
        // If the input bits differ, carry-out is the complement of the
        // sum bit. Equal input bits generate their common value.
        self.carries[self.word] =
            core::array::from_fn(|i| (x[i] & y[i]) | ((x[i] ^ y[i]) & !sum[i]));
        self.word += 1;
        sum
    }

    #[inline]
    fn mix(&mut self, x: &Self::Word, y: &Self::Word, rotate: u32) -> Self::Word {
        core::array::from_fn(|i| (x[i] ^ y[i]).rotate_right(rotate))
    }
}

fn trace<const N: usize>(inputs: [&[u32; 28]; N]) -> (Trace<N>, [[u32; N]; 16]) {
    let mut trace = Trace {
        carries: [[0; N]; ADDS],
        word: 0,
    };
    let column = |j: usize| core::array::from_fn(|i| inputs[i][j]);
    let mut s = core::array::from_fn(|j| match j {
        0..8 => column(j),
        8..12 => [IV[j - 8]; N],
        _ => column(j + 12),
    });
    rounds(&mut trace, &mut s, core::array::from_fn(|i| column(i + 8)));
    debug_assert_eq!(trace.word, ADDS);
    let answers = core::array::from_fn(|j| {
        core::array::from_fn(|i| {
            if j < 8 {
                s[j][i] ^ s[j + 8][i]
            } else {
                s[j][i] ^ inputs[i][j - 8]
            }
        })
    });
    (trace, answers)
}

impl<const N: usize> Trace<N> {
    fn checked(calls: [&[u32; 36]; N]) -> Option<Self> {
        let (trace, answers) = trace(calls.map(|io| io.first_chunk().unwrap()));
        for (j, column) in answers[..8].iter().enumerate() {
            for (io, &word) in calls.iter().zip(column) {
                if io[28 + j] != word {
                    return None;
                }
            }
        }
        Some(trace)
    }

    fn pack<const WORDS: usize>(&self, lane: usize, io: &[u32; 36]) -> [u64; WORDS] {
        const { assert!(WORDS * 2 >= 36 + ADDS) };
        let mut row = [0; WORDS];
        let join = |lo: u32, hi: u32| u64::from(lo) | (u64::from(hi) << 32);
        for (dst, &[lo, hi]) in row.iter_mut().zip(io.as_chunks::<2>().0) {
            *dst = join(lo, hi);
        }
        for (dst, [lo, hi]) in row[18..].iter_mut().zip(self.carries.as_chunks::<2>().0) {
            *dst = join(lo[lane], hi[lane]);
        }
        row
    }
}

/// Compute the first eight output words, for generating benchmark calls.
pub fn compress(input: &[u32; 28]) -> [u32; 8] {
    *compress_xof(input).first_chunk().unwrap()
}

/// All sixteen output words, including the upper half used by BLAKE3 XOF.
/// The caller supplies the counter, block length and flags just as for compress.
pub fn compress_xof(input: &[u32; 28]) -> [u32; 16] {
    trace([input]).1.map(|[word]| word)
}

/// Build the packed witness only when all eight claimed output words match.
pub fn try_witness(io: &[u32; 36]) -> Option<[u64; 256]> {
    Some(Trace::checked([io])?.pack(0, io))
}

/// Evaluate eight independent compressions in lockstep. The three strips
/// hold the same 192-word prefixes as the individual witnesses.
pub fn try_strips(calls: [&[u32; 36]; 8]) -> Option<[[[u64; 64]; 8]; 3]> {
    let trace = Trace::checked(calls)?;
    let mut strips = [[[0; 64]; 8]; 3];
    for (i, io) in calls.into_iter().enumerate() {
        let row = trace.pack::<192>(i, io);
        for (strip, words) in strips.iter_mut().zip(row.as_chunks::<64>().0) {
            strip[i] = *words;
        }
    }
    Some(strips)
}

/// Several 32-bit words side by side, for the word-sliced passes.
#[cfg(any(test, target_arch = "aarch64"))]
pub(crate) trait Lanes: Copy {
    fn zero() -> Self;
    fn xor(self, other: Self) -> Self;
    fn and(self, other: Self) -> Self;
    /// Every lane shifted up by one bit.
    fn shl1(self) -> Self;
    /// Every lane rotated right by `r` bits, `0 < r < 32`.
    fn rotate_right(self, r: u32) -> Self;
    /// `value` in the lanes whose bit of `mask` is set, zero elsewhere.
    fn select(mask: u64, value: u32) -> Self;
}

#[cfg(any(test, target_arch = "aarch64"))]
impl<const N: usize> Lanes for [u32; N] {
    #[inline(always)]
    fn zero() -> Self {
        [0; N]
    }
    #[inline(always)]
    fn xor(self, o: Self) -> Self {
        core::array::from_fn(|i| self[i] ^ o[i])
    }
    #[inline(always)]
    fn and(self, o: Self) -> Self {
        core::array::from_fn(|i| self[i] & o[i])
    }
    #[inline(always)]
    fn shl1(self) -> Self {
        self.map(|x| x << 1)
    }
    #[inline(always)]
    fn rotate_right(self, r: u32) -> Self {
        self.map(|x| x.rotate_right(r))
    }
    #[inline(always)]
    fn select(mask: u64, value: u32) -> Self {
        core::array::from_fn(|i| if (mask >> i) & 1 == 1 { value } else { 0 })
    }
}

// The gate inputs of every adder of several calls as 32-bit words: bit i
// is the x or y input of the adder's gate i. Each is the operand with the
// carry into the bit, so the sum word is their XOR with the other operand,
// as in the linear forms. The same schedule as `Linear`, so gate (a, i) is
// bit i of word a. The calls run in lockstep for the vector units.
#[cfg(any(test, target_arch = "aarch64"))]
struct Operands<'a, W: Lanes> {
    carries: &'a [W; ADDS],
    x: &'a mut [W; ADDS],
    y: &'a mut [W; ADDS],
    word: usize,
}

#[cfg(any(test, target_arch = "aarch64"))]
impl<W: Lanes> Execution for Operands<'_, W> {
    type Word = W;

    #[inline]
    fn add(&mut self, x: &W, y: &W) -> W {
        let cin = self.carries[self.word].shl1();
        self.x[self.word] = x.xor(cin);
        self.y[self.word] = y.xor(cin);
        self.word += 1;
        x.xor(*y).xor(cin)
    }

    #[inline]
    fn mix(&mut self, x: &W, y: &W, rotate: u32) -> W {
        x.xor(*y).rotate_right(rotate)
    }
}

/// The x and y inputs of all product gates of the calls in the lanes, 32 per
/// adder, from their 36 input and output words and 336 carry words. Bit i
/// of `active` is clear for a padding call in lane i, whose IV constants are
/// zero like the rest of its wires.
#[cfg(any(test, target_arch = "aarch64"))]
pub(crate) fn adder_operands<W: Lanes>(
    io: &[W; 36],
    carries: &[W; ADDS],
    active: u64,
    x: &mut [W; ADDS],
    y: &mut [W; ADDS],
) {
    let mut s: [W; 16] = core::array::from_fn(|j| match j {
        0..8 => io[j],
        8..12 => W::select(active, IV[j - 8]),
        _ => io[j + 12],
    });
    let mut exec = Operands {
        carries,
        x,
        y,
        word: 0,
    };
    rounds(&mut exec, &mut s, core::array::from_fn(|i| io[i + 8]));
    debug_assert_eq!(exec.word, ADDS);
}

/// Additive coordinates used by the forward linear circuit. Default is zero.
pub trait Bit: Copy + Default {
    fn xor(self, rhs: Self) -> Self;
}

impl Bit for u64 {
    #[inline]
    fn xor(self, rhs: Self) -> Self {
        self ^ rhs
    }
}

impl Bit for F192 {
    #[inline]
    fn xor(self, rhs: Self) -> Self {
        self + rhs
    }
}

struct Linear<Read, Emit> {
    carry: Read,
    emit: Emit,
    pos: usize,
}

impl<T: Bit, Read: Fn(usize) -> T, Emit: FnMut(usize, Triple<T>)> Execution for Linear<Read, Emit> {
    type Word = [T; 32];

    #[inline]
    fn add(&mut self, x: &Self::Word, y: &Self::Word) -> Self::Word {
        let p = self.pos;
        self.pos += 32;
        let mut sum = [T::default(); 32];
        let mut cin = T::default();
        for i in 0..32 {
            let cout = (self.carry)(p + i);
            let left = x[i].xor(cin);
            // For bits, (x + cin)(y + cin) + cin is the majority bit.
            // Supply only linear forms here. The sumcheck evaluates the product.
            (self.emit)(
                p + i,
                Triple {
                    x: left,
                    y: y[i].xor(cin),
                    z: cin.xor(cout),
                },
            );
            sum[i] = left.xor(y[i]);
            cin = cout;
        }
        sum
    }

    #[inline]
    fn mix(&mut self, x: &Self::Word, y: &Self::Word, rotate: u32) -> Self::Word {
        core::array::from_fn(|i| {
            let j = (i + rotate as usize) & 31;
            x[j].xor(y[j])
        })
    }
}

// Stream the linear forms in gate order so each consumer can retain
// just the components it uses, or immediately accumulate the product.
pub(crate) fn for_each_wire<T: Bit>(values: &[T], one: T, emit: impl FnMut(usize, Triple<T>)) {
    for_each_wire_at(|i| values[i], one, emit)
}

// Read one coordinate at a time so the dense sumcheck can supply the
// difference of two witnesses without materializing another field row.
// The field-valued state and message arrays are tens of KiB. Keep one
// copy per active leaf computation, outside the recursive Rayon frames.
#[inline(never)]
pub fn for_each_wire_at<T: Bit>(
    read: impl Fn(usize) -> T,
    one: T,
    emit: impl FnMut(usize, Triple<T>),
) {
    let word = |i: usize| core::array::from_fn(|j| read(32 * i + j));
    let mut s = [[T::default(); 32]; 16];
    for (i, cell) in s[..8].iter_mut().enumerate() {
        *cell = word(i);
    }
    for (i, iv) in IV.into_iter().enumerate() {
        s[i + 8] = core::array::from_fn(|j| {
            if (iv >> j) & 1 != 0 {
                one
            } else {
                T::default()
            }
        });
        s[i + 12] = word(i + 24);
    }
    let mut exec = Linear {
        carry: |i| read(IO_BITS + i),
        emit,
        pos: 0,
    };
    rounds(&mut exec, &mut s, core::array::from_fn(|i| word(i + 8)));
    debug_assert_eq!(exec.pos, ADDS * 32);
    for i in 0..8 {
        let claimed = word(28 + i);
        for j in 0..32 {
            let z = s[i][j].xor(s[i + 8][j]).xor(claimed[j]);
            (exec.emit)(
                exec.pos,
                Triple {
                    x: T::default(),
                    y: T::default(),
                    z,
                },
            );
            exec.pos += 1;
        }
    }
    debug_assert_eq!(exec.pos, TRIPLES);
}

/// Evaluate all linear forms on a folded witness. Pass the same linear
/// combination of ones as used when folding the input witnesses.
pub fn wires(values: &[F192], one: F192, out: &mut [Triple]) {
    for_each_wire(values, one, |i, g| out[i] = g);
}

/// Evaluate 64 transposed witnesses, one Boolean instance per lane of a u64.
#[cfg(test)]
pub fn wires_u64(values: &[u64], one: u64, out: &mut [Triple<u64>]) {
    for_each_wire(values, one, |i, g| out[i] = g);
}

// A reverse pass through precisely the same schedule gives the public
// transpose of the linear wiring map, including the four constant IV words.
pub(crate) fn transpose(weights: &[Triple]) -> (Vec<F192>, F192) {
    transpose_with_xof(weights, None)
}

/// Add a linear combination of the upper four little-endian u64 outputs
/// before reversing the round schedule. This uses the very same state
/// and carries as the low digest, without enlarging an ordinary row.
pub fn transpose_with_xof(weights: &[Triple], upper: Option<[F192; 4]>) -> (Vec<F192>, F192) {
    const INPUTS: usize = IO_BITS / 32 + ADDS;
    const OFFSET: usize = INPUTS + 4;
    enum Op {
        Add(usize, usize, usize),
        Mix(usize, usize, usize),
    }
    #[derive(Default)]
    struct Tape {
        ops: Vec<Op>,
        adds: usize,
    }
    impl Execution for Tape {
        type Word = usize;
        fn add(&mut self, &a: &usize, &b: &usize) -> usize {
            let next = OFFSET + self.ops.len();
            self.ops.push(Op::Add(a, b, self.adds));
            self.adds += 1;
            next
        }
        fn mix(&mut self, &a: &usize, &b: &usize, r: u32) -> usize {
            let next = OFFSET + self.ops.len();
            self.ops.push(Op::Mix(a, b, r as usize));
            next
        }
    }
    let mut tape = Tape::default();
    let mut s = core::array::from_fn(|i| match i {
        0..8 => i,
        8..12 => INPUTS + i - 8,
        _ => 24 + i - 12,
    });
    rounds(&mut tape, &mut s, core::array::from_fn(|i| 8 + i));
    let mut adj = vec![[F192::ZERO; 32]; OFFSET + tape.ops.len()];
    for i in 0..8 {
        for j in 0..32 {
            let w = weights[ADDS * 32 + i * 32 + j].z;
            for t in [s[i], s[i + 8], 28 + i] {
                adj[t][j] += w;
            }
        }
    }
    if let Some(upper) = upper {
        for i in 0..8 {
            for j in 0..32 {
                let w = upper[i / 2] * F192::new(1 << (32 * (i % 2) + j), 0, 0);
                adj[s[i + 8]][j] += w;
                adj[i][j] += w;
            }
        }
    }
    for (index, op) in tape.ops.into_iter().enumerate().rev() {
        let out = adj[OFFSET + index];
        match op {
            Op::Mix(a, b, rot) => {
                for (j, w) in out.into_iter().enumerate() {
                    let bit = (j + rot) & 31;
                    adj[a][bit] += w;
                    adj[b][bit] += w;
                }
            }
            Op::Add(a, b, add) => {
                let carry = IO_BITS / 32 + add;
                for (j, w) in out.into_iter().enumerate() {
                    let Triple { x, y, z } = weights[32 * add + j];
                    adj[a][j] += w + x;
                    adj[b][j] += w + y;
                    adj[carry][j] += z;
                    if j > 0 {
                        adj[carry][j - 1] += w + x + y + z;
                    }
                }
            }
        }
    }
    let mut constant = F192::ZERO;
    for (i, iv) in IV.into_iter().enumerate() {
        for (j, &weight) in adj[INPUTS + i].iter().enumerate() {
            if iv >> j & 1 == 1 {
                constant += weight;
            }
        }
    }
    adj.truncate(INPUTS);
    (adj.into_flattened(), constant)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_adder_agreement() {
        // Exercise all assignments together. Bit 0 generates the desired
        // incoming carry so bit 1 can test the full-adder constraint.
        let mut x = [0u64; 32];
        let mut y = [0u64; 32];
        let mut carries = [0u64; 32];
        let mut expected_sum = 0;
        let mut rejected = 0;
        let lines = include_str!("../../formal/blake3.tsv").lines();
        assert_eq!(lines.clone().count(), 16);
        for (i, line) in lines.enumerate() {
            let [a, b, cin, cout, sum, ok]: [u64; 6] = line
                .split_whitespace()
                .map(|w| w.parse().unwrap())
                .collect::<Vec<_>>()
                .try_into()
                .unwrap();
            assert_eq!(8 * a + 4 * b + 2 * cin + cout, i as u64);
            x[0] |= cin << i;
            y[0] |= cin << i;
            x[1] |= a << i;
            y[1] |= b << i;
            carries[0] |= cin << i;
            carries[1] |= cout << i;
            expected_sum |= sum << i;
            rejected |= (1 ^ ok) << i;
            let mut t = Trace {
                carries: [[0; 1]; ADDS],
                word: 0,
            };
            let [word] = t.add(&[(2 * a + cin) as u32], &[(2 * b + cin) as u32]);
            assert_eq!(u64::from(word >> 1 & 1), sum);
            assert_eq!(u64::from(t.carries[0][0] >> 1 & 1) == cout, ok == 1);
        }
        let mut gates = [Triple::default(); 32];
        let mut circuit = Linear {
            carry: |i| carries[i],
            emit: |i, g| gates[i] = g,
            pos: 0,
        };
        assert_eq!(circuit.add(&x, &y)[1], expected_sum);
        let g = gates[1];
        assert_eq!((g.x & g.y) ^ g.z, rejected);
    }

    // Compute the output independently using the standard BLAKE3 library.
    fn example(lane: u32) -> [u32; 36] {
        let key = [lane as u8; 32];
        let counter = (9 << 54) | (u64::from(lane) << 25) | 0x2345_6789;
        let n = [16, 32, 48, 64][lane as usize % 4];
        let mut msg = [0; 64];
        for (i, b) in msg[..n].iter_mut().enumerate() {
            *b = (i as u8).wrapping_mul(37) ^ lane as u8;
        }
        let mut out = [0; 32];
        let mut reader = blake3::Hasher::new_keyed(&key)
            .update(&msg[..n])
            .finalize_xof();
        reader.set_position(counter * 64);
        reader.fill(&mut out);
        let mut io = [0; 36];
        let mut write = |index: usize, data: &[u8]| {
            for (i, &word) in data.as_chunks::<4>().0.iter().enumerate() {
                io[index + i] = u32::from_le_bytes(word);
            }
        };
        write(0, &key);
        write(8, &msg);
        write(28, &out);
        io[24..28].copy_from_slice(&[counter as u32, (counter >> 32) as u32, n as u32, 27]);
        io
    }

    #[test]
    fn eight_calls_match_scalar_strips_and_check_every_digest_word() {
        for start in (0..64).step_by(8) {
            let mut calls = core::array::from_fn(|i| example(start + i as u32));
            let strips = try_strips(calls.each_ref()).unwrap();
            for (i, call) in calls.iter().enumerate() {
                let row = try_witness(call).unwrap();
                for (actual, expected) in strips.iter().zip(row.as_chunks::<64>().0) {
                    assert_eq!(&actual[i], expected);
                }
            }
            for lane in 0..8 {
                for j in 28..36 {
                    calls[lane][j] ^= 1 << (start % 32);
                    assert!(try_strips(calls.each_ref()).is_none());
                    calls[lane][j] ^= 1 << (start % 32);
                }
            }
        }
    }

    fn packed() -> Vec<u64> {
        let mut values = vec![0; 16384];
        for lane in 0..64 {
            let io = example(lane);
            assert_eq!(compress(io[..28].try_into().unwrap()), io[28..]);
            let w = try_witness(&io).unwrap();
            assert!(w[(36 + ADDS) / 2..].iter().all(|&x| x == 0));
            for (i, v) in values.iter_mut().enumerate() {
                *v |= ((w[i / 64] >> (i % 64)) & 1) << lane;
            }
        }
        values
    }

    #[test]
    fn simultaneous_evaluation_rejects_corrupt_carries_and_outputs() {
        let mut v = packed();
        let mut out = vec![Triple::default(); TRIPLES];
        wires_u64(&v, u64::MAX, &mut out);
        assert!(out.iter().all(|t| t.x & t.y == t.z));
        for idx in [IO_BITS, IO_BITS + ADDS * 32 - 1, 28 * 32, IO_BITS - 1] {
            v[idx] ^= 4;
            wires_u64(&v, u64::MAX, &mut out);
            let errors = out.iter().fold(0, |acc, t| acc | ((t.x & t.y) ^ t.z));
            assert_eq!(errors, 4);
            v[idx] ^= 4;
        }
    }

    #[test]
    fn linear_forms_commute_with_folding() {
        let v = packed();
        let mut lanes = vec![Triple::default(); TRIPLES];
        wires_u64(&v, u64::MAX, &mut lanes);
        let fold = |bits: u64| {
            let a = if bits & 1 != 0 {
                F192::new(2, 3, 4)
            } else {
                F192::ZERO
            };
            let b = if bits >> 63 != 0 {
                F192::new(5, 6, 7)
            } else {
                F192::ZERO
            };
            a + b
        };
        let input = v.into_iter().map(fold).collect::<Vec<_>>();
        let mut folded = vec![Triple::default(); TRIPLES];
        wires(&input, fold(u64::MAX), &mut folded);
        for (f, b) in folded.iter().zip(lanes) {
            assert_eq!((f.x, f.y, f.z), (fold(b.x), fold(b.y), fold(b.z)));
        }
    }

    #[test]
    fn adder_operands_match_the_linear_forms_bit_for_bit() {
        let v = packed();
        let mut lanes = vec![Triple::default(); TRIPLES];
        wires_u64(&v, u64::MAX, &mut lanes);
        for lane in 0..64u32 {
            let io = example(lane);
            let w = try_witness(&io).unwrap();
            let words: Vec<u32> = w
                .iter()
                .flat_map(|&x| [x as u32, (x >> 32) as u32])
                .collect();
            let mut x = [[0u32; 1]; ADDS];
            let mut y = [[0u32; 1]; ADDS];
            let io1: [[u32; 1]; 36] = io.map(|w| [w]);
            let carries: [[u32; 1]; ADDS] = core::array::from_fn(|a| [words[36 + a]]);
            adder_operands(&io1, &carries, 1, &mut x, &mut y);
            for a in 0..ADDS {
                for i in 0..32 {
                    let g = lanes[32 * a + i];
                    assert_eq!(
                        u64::from((x[a][0] >> i) & 1),
                        (g.x >> lane) & 1,
                        "lane {lane} adder {a} bit {i}"
                    );
                    assert_eq!(
                        u64::from((y[a][0] >> i) & 1),
                        (g.y >> lane) & 1,
                        "lane {lane} adder {a} bit {i}"
                    );
                }
            }
        }
        // A padding call has every wire zero, IV included.
        let mut x = [[1u32; 1]; ADDS];
        let mut y = [[1u32; 1]; ADDS];
        adder_operands(&[[0]; 36], &[[0]; ADDS], 0, &mut x, &mut y);
        assert!(x.iter().chain(&y).all(|&w| w == [0]));
    }

    #[test]
    fn upper_half_matches_standard_xof_and_transpose() {
        let key = core::array::from_fn(|j| 7 + j as u8 * 3);
        let msg: [u8; 64] = core::array::from_fn(|j| (j as u8).wrapping_mul(47));
        for n in [0, 1, 23, 32, 63, 64] {
            let mut input = [0; 28];
            let mut block = [0; 64];
            block[..n].copy_from_slice(&msg[..n]);
            for (dst, src) in input
                .iter_mut()
                .zip(key.as_chunks().0.iter().chain(block.as_chunks().0))
            {
                *dst = u32::from_le_bytes(*src);
            }
            input[26] = n as u32;
            input[27] = 1 | 2 | 8 | 16;
            let words = compress_xof(&input);
            let mut expected = [0; 64];
            blake3::Hasher::new_keyed(&key)
                .update(&block[..n])
                .finalize_xof()
                .fill(&mut expected);
            assert_eq!(
                expected.as_slice(),
                words.map(u32::to_le_bytes).as_flattened()
            );
            let mut io = [0; 36];
            io[..28].copy_from_slice(&input);
            io[28..].copy_from_slice(&words[..8]);
            let row = try_witness(&io).unwrap();
            for i in 0..4 {
                let mut upper = [F192::ZERO; 4];
                upper[i] = F192::new(41, 73, 97);
                let (coeff, c) = transpose_with_xof(&vec![Triple::default(); TRIPLES], Some(upper));
                let got = coeff.iter().enumerate().fold(c, |v, (j, &w)| {
                    if row[j / 64] >> (j % 64) & 1 != 0 {
                        v + w
                    } else {
                        v
                    }
                });
                let word = u64::from_le_bytes(expected.as_chunks().0[4 + i]);
                assert_eq!(got, upper[i] * F192::new(word, 0, 0));
            }
        }
    }

    #[test]
    fn rejects_wrong_answer() {
        let mut io = example(7);
        io[35] ^= 1;
        assert!(try_witness(&io).is_none());
    }
}
