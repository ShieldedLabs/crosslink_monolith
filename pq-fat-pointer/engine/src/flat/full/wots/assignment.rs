//! Numeric WOTS assignment. The original wire builder supplies the circuit
//! and reference evaluation. This module retains every operand and test,
//! in that circuit's order, without constructing intermediate bit wires.
use super::*;

struct Assignment<'a> {
    words: &'a mut Vec<F64>,
    p: &'a mut rows::Products,
    valid: bool,
}

fn select(bit: u64, v: F) -> F {
    debug_assert!(bit <= 1);
    let m = bit.wrapping_neg();
    F::new(v.c0 & m, v.c1 & m, v.c2 & m)
}

fn pack(bits: &[u8]) -> u64 {
    debug_assert!(bits.len() <= 64);
    bits.iter()
        .enumerate()
        .fold(0, |v, (i, &x)| v | (u64::from(x) << i))
}

impl Assignment<'_> {
    fn bits(&mut self, bits: &[u8]) {
        // All callers produce actual bits by a comparison or an AND
        // with one. Their Boolean equations hold by construction.
        debug_assert!(bits.iter().all(|&x| x <= 1));
        self.words.extend(bits.iter().map(|&x| F64(u64::from(x))));
        self.p.bits.extend_from_slice(bits);
    }

    fn equal(&mut self, equal: bool) {
        self.p.push_base([F64::ZERO; 2]);
        self.valid &= equal;
    }

    fn rank(&mut self, subset: u64, n: usize, k: usize, field: u64, width: usize) {
        // The wire recurrence starts at e_0. A descending sweep moves
        // its one to the next position iff that position is updated
        // and the selected flag is set. A clipped or full counter stays
        // in place, including on bad counts until the checks reject.
        let mut state = 0;
        let mut code = F64::ONE;
        for (i, table) in binomial_powers()[..n].iter().enumerate() {
            let yes = subset >> i & 1 == 1;
            if i >= k {
                let full = state == k;
                self.p
                    .push_base([F64(u64::from(full)), F64(u64::from(yes))]);
                self.valid &= !(full && yes);
            }
            let lo = k.saturating_sub(n - i);
            let hi = k.min(i + 1);
            let present = (lo..hi).contains(&state);
            // The first multiplication has a constant left operand and
            // emits no gate. Subsequent runs go from hi-1 down to lo.
            if i != 0 {
                let one = present.then(|| hi - 1 - state);
                self.p.push_one_hot(hi - lo, one, yes);
                let at = self.words.len();
                self.words.resize(at + hi - lo, F64::ZERO);
                if let Some(j) = one {
                    self.words[at + j] = F64(u64::from(yes));
                }
            }
            // The single selected term has index state+1. The first
            // position's out-of-range binomial has power one.
            let term = if present && yes {
                state += 1;
                table[state]
            } else {
                F64::ONE
            };
            // Code stays constant until the second position.
            if i >= 2 {
                self.p.push_base([code, term]);
                code = code * term;
                self.words.push(code);
            } else {
                code = term;
            }
        }
        self.equal(state == k);
        let mut g = F64::G;
        let mut value = F64::ONE;
        for i in 0..width {
            let bit = field >> i & 1;
            let term = F64(1 ^ (bit.wrapping_neg() & (g.0 ^ 1)));
            if i != 0 {
                self.p.push_base([value, term]);
                value = value * term;
                self.words.push(value);
            } else {
                value = term;
            }
            g = g * g;
        }
        self.equal(code == value);
    }

    fn digits(&mut self, msg: [u64; 2], advice: [u8; 64]) -> [[u8; 4]; 64] {
        let mut message = 0u128;
        for (j, word) in msg.into_iter().enumerate() {
            let bits = std::array::from_fn::<_, 64, _>(|i| (word >> i & 1) as u8);
            self.bits(&bits);
            let decoded = pack(&bits);
            self.equal(word == decoded);
            message |= u128::from(decoded) << (64 * j);
        }
        let y = advice.map(|n| std::array::from_fn::<_, 4, _>(|i| u8::from(i < usize::from(n))));
        self.bits(y.as_flattened());
        for row in &y {
            for pair in row.windows(2) {
                let a = u64::from(pair[1]);
                let b = u64::from(1 ^ pair[0]);
                self.p.push_base([F64(a), F64(b)]);
                self.valid &= a & b == 0;
            }
        }
        let mut offset = 0;
        for (d, (n, k, width)) in GROUPS.into_iter().enumerate() {
            let subset = if d == 0 {
                pack(&y.map(|row| row[0] ^ 1))
            } else {
                let mut slots = advice.iter().copied().filter(|&v| v as usize >= d);
                let mut bits = [0u8; 64];
                for bit in &mut bits[..n] {
                    *bit = u8::from(slots.next() == Some(d as u8));
                }
                self.bits(&bits[..n]);
                let subset = pack(&bits[..n]);
                let mut packed = 0u64;
                for (i, row) in y.iter().enumerate().rev() {
                    let available = u64::from(row[d - 1]);
                    let selected = available ^ u64::from(row[d]);
                    // At most 63 bits precede the last update. Multiplying
                    // by the polynomial 1 + X needs no field reduction.
                    let shifted = packed ^ (packed << 1);
                    let product = shifted & available.wrapping_neg();
                    if i != 63 {
                        self.p.push_base([F64(available), F64(shifted)]);
                        self.words.push(F64(product));
                    }
                    packed ^= product ^ selected;
                }
                self.equal(packed == subset);
                subset
            };
            self.rank(subset, n, k, (message >> offset) as u64, width);
            offset += width;
        }
        y
    }

    fn labels(&mut self, y: &[[u8; 4]; 64], advice: [u8; STEPS]) {
        use primitives::field::mul2;
        let bits = advice.map(|byte| std::array::from_fn::<_, 8, _>(|i| byte >> i & 1));
        self.bits(bits.as_flattened());
        let Labels { powers, deltas } = label_table();
        let mut streams = [F::ZERO; 4];
        for (c, row) in y.iter().enumerate().rev() {
            // digits constructs a prefix of ones by definition, so the
            // telescoping power differences reduce to this single shift.
            let d = row.iter().map(|&v| usize::from(v)).sum::<usize>();
            let shift = powers[d];
            let mut blocks = [F::ZERO; 4];
            for delta in &deltas[c][..d] {
                for i in 0..4 {
                    blocks[i] += delta[i];
                }
            }
            // Initial streams are the constant zero.
            if c != 63 {
                for i in [0, 2] {
                    let pair = [streams[i], streams[i + 1]];
                    self.p.ext.extend(pair.map(|x| [x, shift]));
                    for (j, z) in mul2(pair, [shift; 2]).into_iter().enumerate() {
                        self.words.extend(z.to_limbs().map(F64));
                        blocks[i + j] += z;
                    }
                }
            }
            streams = blocks;
        }
        for (i, stream) in streams.into_iter().enumerate() {
            let mut supplied = F::ZERO;
            for (j, row) in bits.iter().enumerate() {
                supplied += select(u64::from(row[2 * i]), powers[j])
                    + select(u64::from(row[2 * i + 1]), powers[j + STEPS]);
            }
            self.equal(supplied == stream);
        }
        for row in bits {
            let x = u64::from(row[0]);
            let y = u64::from(row[1]);
            self.p.push_base([F64(x), F64(y)]);
            self.words.push(F64(x & y));
        }
    }
}

pub(super) fn assign<'a>(
    b: &'a Builder,
    msg: [W<'a>; 2],
    advice: [u8; 64],
    ordered: [u8; STEPS],
) -> Schedule<'a> {
    let mut y = [[0u8; 4]; 64];
    b.assign_row(|words, p| {
        let mut row = Assignment {
            words,
            p,
            valid: true,
        };
        y = row.digits(msg.map(W::base), advice);
        row.labels(&y, ordered);
        row.valid
    });
    Schedule {
        y: y.map(|r| b.row_bytes(r)),
        counters: b.row_bytes(ordered),
        last: b.row_bytes(ordered.map(|x| u8::from(x & 3 == 3))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_hot_runs_match_individual_products() -> Result<()> {
        for len in 1..=23 {
            for pos in 0..=len {
                let one = (pos < len).then_some(pos);
                for yes in [false, true] {
                    for mixed in [false, true] {
                        // Unpacked prefix and packed suffix expose offsets
                        // in both output buffers when a run changes route.
                        let mut flags = vec![true; len + 2];
                        flags[0] = false;
                        if mixed {
                            flags[1 + len / 2] = false;
                        }
                        let mask = rows::Mask::new(&flags, flags.len())?;
                        let build = |fast| -> Result<_> {
                            let mut products = rows::Products::default();
                            products.reserve_base(flags.len(), mask.as_ref());
                            products.push_base([F64(19), F64(257)]);
                            if fast {
                                products.push_one_hot(len, one, yes);
                            } else {
                                for i in 0..len {
                                    products
                                        .push_base([F64(u64::from(i == pos)), F64(u64::from(yes))]);
                                }
                            }
                            products.push_base([F64::ONE, F64::ONE]);
                            products.finish_base()?;
                            Ok(products)
                        };
                        assert_eq!(build(false)?, build(true)?);
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn direct_schedule_matches_symbolic_wires() -> Result<()> {
        for m in [
            0,
            1,
            u128::MAX,
            1 << 57,
            1 << 92,
            1 << 116,
            0x1710babe_9181add8_6783a5e2_fdb0195d,
        ] {
            let ds = crate::signature_trace::wots_digits(m);
            let build = |fast, message: u128, digits_in, ordered, flags: &[bool]| -> Result<_> {
                let mask = rows::Mask::new(flags, flags.len())?;
                let b = Builder::new(arith::Mode::Row);
                b.assign_row(|_, p| {
                    p.reserve_base(flags.len(), mask.as_ref());
                    true
                });
                let msg = [b.word(message as u64), b.word((message >> 64) as u64)];
                let Schedule { y, counters, last } = if fast {
                    assign(&b, msg, digits_in, ordered)
                } else {
                    let y = digits(&b, msg, digits_in, false);
                    let (counters, last) = labels(&b, &y, ordered, false);
                    Schedule { y, counters, last }
                };
                let output = (
                    y.map(|row| row.map(W::base)),
                    counters.map(W::base),
                    last.map(W::base),
                );
                let mut p = b.take()?.products;
                p.finish_base()?;
                let a = b.finish()?;
                Ok((output, a.size, a.words, p))
            };
            let mut ordered = sequence(ds);
            let mut expected = build(false, m, ds, ordered, &[])?;
            assert_eq!(build(true, m, ds, ordered, &[])?, expected);
            // Artificial mask for this test only. Full signer tests exercise
            // the public template's actual mask, independent of the message.
            let flags: Vec<_> = expected
                .3
                .base
                .iter()
                .map(|&[x, y]| (x.0 | y.0) <= 1)
                .collect();
            expected
                .3
                .compact(&flags, flags.iter().filter(|&&flag| flag).count())?;
            assert_eq!(build(true, m, ds, ordered, &flags)?, expected);
            for i in [0, 57, 92, 116] {
                assert!(build(true, m ^ (1 << i), ds, ordered, &[]).is_err());
            }
            for bad in [[0; 64], [4; 64]] {
                assert!(build(true, m, bad, ordered, &[]).is_err());
            }
            ordered[STEPS - 1] ^= 0x81;
            assert!(build(true, m, ds, ordered, &[]).is_err());
        }
        Ok(())
    }
}
