//! Experimental full verification of two flat v5 proofs. The circuit and
//! protocol under development here are separate from the partial WHIR merge.
use super::*;
use crate::gkr;
use native_blake3::engine::Triple;

mod align;
mod arith;
mod equations;
mod factors;
mod hash;
mod merkle;
mod proof;
mod roster;
mod rows;
mod signature;
mod transcript;
mod whir;
mod wots;
use arith::{Builder, W};
use proof::Session;

use pq_statement::compact as wire;
use transcript::Reader;

/// Experimental parent revision, flat version, suite, log inverse rate, arity.
/// There is no alternate child profile or legacy dispatch in this decoder.
pub const PROFILE: [u8; 12] = compact::FULL_PROFILE;
pub const LIMIT: usize = compact::FULL_LIMIT;

struct Advice<'p> {
    prefix: &'p [u8],
    tape: verifier::Read,
    ctx: Instance,
}
struct Pair<'p> {
    statements: [Statement; 2],
    advice: Option<[Advice<'p>; 2]>,
}

fn statements(public: [&[u8]; 2]) -> Result<[Statement; 2]> {
    let decode = |bytes: &[u8]| -> Result<Statement> {
        let st = wire::decode(bytes).map_err(anyhow::Error::msg)?;
        ensure!(wire::encode(&st) == bytes, "noncanonical statement");
        roster::counts(&st)?;
        Ok(st)
    };
    Ok([decode(public[0])?, decode(public[1])?])
}

fn parameters(public: [&[u8]; 2]) -> (Digest, Digest) {
    let iv = Digest(proof_hash::label(&PROFILE));
    let input = [PROFILE.as_slice(), public[0], public[1]].concat();
    (iv, Digest(proof_hash::hash(&proof_hash::MERGE, &input)))
}

fn advice<'p>(st: &Statement, packet: &'p [u8]) -> Result<Advice<'p>> {
    let (prefix, ctx, tape) = v5::verified_advice(st, packet)?;
    Ok(Advice { prefix, tape, ctx })
}

impl Pair<'_> {
    fn child(
        &self,
        i: usize,
        b: &Builder,
        s: &mut Session<'_, '_>,
        parallel: bool,
        output: Option<Vec<proof::Slots<'_>>>,
    ) -> Result<()> {
        let st = &self.statements[i];
        let child = self.advice.as_ref().map(|v| &v[i]);
        let prefix = child.map(|a| a.prefix);
        let key = words(&st.context.vote.identity());
        let begin = |session: &mut Session<'_, '_>| -> Result<_> {
            let input = roster::admit(b, st, prefix, session)?;
            let n = input.paths.len();
            let bytes = wire::ROW * usize::from(st.context.seats) + wire::HINT * n;
            // A cached row assignment is usable only with the exact
            // seed, key and inputs produced by this child's circuit.
            if let Some(a) = child.filter(|_| parallel) {
                ensure!(
                    a.ctx.key == key
                        && hash::constant(b, &a.ctx.seed.0).map(W::value)
                            == input.seed.map(W::value),
                    "unexpected assignment seed or key"
                );
                ensure!(
                    a.ctx.paths.len() == n
                        && a.ctx.paths.iter().zip(&input.paths).all(|(expected, got)| {
                            expected.pk == got.pk.map(|w| w.value().c0)
                                && expected.finalizer
                                    == got.finalizer.map(|w| w.value().c0)
                                && expected.p == got.p.map(|w| w.value().c0)
                                && expected.salt == got.salt.map(|w| w.value().c0)
                                && expected.digest == got.digest.map(|w| w.value().c0)
                                && expected.messages
                                    == got.messages.map(|p| p.map(|w| w.value().c0))
                                && expected.root == got.root.map(|w| w.value().c0)
                        }),
                    "unexpected signer input"
                );
            }
            let mut reader = Reader::new(b, child.map(|a| &a.tape), input.seed, bytes);
            let ctx = equations::Layout(n);
            let opening = equations::begin(&mut reader, &ctx);
            session.flush(b)?;
            let plan = signature::Plan::new(b, &opening.links, key, &input.paths)?;
            let finish = move |session: &mut Session<'_, '_>| {
                equations::finish(&mut reader, &ctx, opening)?;
                reader.finish()?;
                session.flush(b)
            };
            Ok((plan, n, finish))
        };

        if !parallel {
            let (plan, _, finish) = begin(s)?;
            plan.finish(b, s, None)?;
            return finish(s);
        }

        // The assignment worker owns only numeric data. It cannot alter
        // the tape, the session, or the order of the committed wires.
        let a = child.ok_or_else(|| anyhow::anyhow!("missing signer advice"))?;
        ensure!(
            a.ctx.paths.len() == roster::counts(st)?.1,
            "unexpected signer cache length"
        );
        let mut assignment = None;
        let (plan, tail) = rayon::in_place_scope(|scope| {
            scope.spawn(|_| assignment = Some(signature::preview(a, output)));
            let (plan, n, finish) = begin(s)?;
            let tail = b.tail(3 * n, || finish(s))?;
            Ok::<_, anyhow::Error>((plan, tail))
        })?;
        let assigned = assignment.expect("assignment worker joined")?;
        plan.finish(b, s, Some(assigned))?;
        b.append_tail(tail)
    }
}

impl proof::Program for Pair<'_> {
    fn synthesize(&self, b: &Builder, s: &mut Session<'_, '_>) -> Result<()> {
        self.child(0, b, s, false, None)?;
        self.child(1, b, s, false, None)
    }

    fn prepare(&self, mode: arith::Mode) -> Result<arith::Data> {
        self.prepare_with(mode, [None, None])
    }

    fn for_commit(&self) -> Result<(arith::Data, Option<proof::Staging>)> {
        if cfg!(any(
            all(target_os = "linux", target_arch = "x86_64"),
            all(target_os = "macos", target_arch = "aarch64")
        )) && low_memory() == 0
            && self
                .advice
                .as_ref()
                .is_some_and(|a| a.iter().all(|child| child.ctx.paths.len() == 1024))
        {
            let mut staging = proof::Staging::full()?;
            let [a, b] = staging.rows();
            let data = self.prepare_with(arith::Mode::Witness, [Some(a), Some(b)])?;
            return Ok((data, Some(staging)));
        }
        Ok((self.prepare(arith::Mode::Witness)?, None))
    }
}

impl Pair<'_> {
    // No transcript messages are exchanged in the shape and witness passes.
    // Each child records local wire indices. Forward right-hand claims into
    // the second subrange of each lane when replaying its reductions.
    fn prepare_with(
        &self,
        mode: arith::Mode,
        outputs: [Option<Vec<proof::Slots<'_>>>; 2],
    ) -> Result<arith::Data> {
        assert!(matches!(mode, arith::Mode::Witness | arith::Mode::Count));
        let build = |i, output| -> Result<arith::Data> {
            let b = Builder::new(mode);
            self.child(
                i,
                &b,
                &mut Session::Prepare,
                mode == arith::Mode::Witness,
                output,
            )?;
            b.finish()
        };
        let [left, right] = outputs;
        let (a, b) = rayon::join(|| build(0, left), || build(1, right));
        let (mut left, right) = (a?, b?);
        ensure!(
            left.blocks.len() == 1 && right.blocks.len() == 1,
            "expected one signer group per child"
        );
        let shift = left.size.words;
        left.uppers
            .extend(right.uppers.into_iter().map(|i| i + shift));
        if mode == arith::Mode::Witness {
            left.steps.push(proof::Step::Next {
                hash: 64 * left.size.calls,
                words: shift,
            });
            left.steps.extend(right.steps);
        }
        left.size.calls += right.size.calls;
        left.size.segments += right.size.segments;
        left.size.words += right.size.words;
        left.size.gates += right.size.gates;
        left.size.groups[1] = right.size.groups[0];
        left.calls.extend(right.calls);
        left.words.extend(right.words);
        left.blocks.extend(right.blocks);
        left.tables.extend(right.tables);
        Ok(left)
    }
}

/// Prove two complete v5 verifications. Standalone verification screens
/// relay inputs. The circuit independently enforces the normalized relation.
pub fn prove(public: [&[u8]; 2], children: [&[u8]; 2]) -> Result<Vec<u8>> {
    let statements = statements(public)?;
    // Same two v5 predicates as compact::check_children. Only a verified
    // child can reach its advice parser. Preserve the caller's order even
    // when the right-hand worker completes first.
    // statements() checked both canonical encodings against public.
    let checked = |i: usize| advice(&statements[i], children[i]);
    let (left, right) = rayon::join(|| checked(0), || checked(1));
    let (first, second) = (left?, right?);
    let pair = Pair {
        statements,
        advice: Some([first, second]),
    };
    let (iv, seed) = parameters(public);
    let body = proof::prove(&pair, iv, seed)?;
    ensure!(body.len() <= LIMIT - PROFILE.len(), "oversized full parent");
    Ok([PROFILE.as_slice(), body.as_slice()].concat())
}

struct NativeParent;

impl compact::ParentKernel for NativeParent {
    fn verify(first: &[u8], second: &[u8], body: &[u8]) -> bool {
        let public = [first, second];
        let Ok(statements) = statements(public) else {
            return false;
        };
        let pair = Pair {
            statements,
            advice: None,
        };
        let (iv, seed) = parameters(public);
        proof::verify(&pair, iv, seed, body).is_ok()
    }
}

/// Verify against an externally pinned profile and ordered public statements.
/// Only the parent WHIR transcript is present. No child data is parsed here.
pub fn verify(profile: &[u8], public: [&[u8]; 2], packet: &[u8]) -> bool {
    compact::verify_parent::<NativeParent>(profile, public[0], public[1], packet)
}

/// Pin each vote and chain roster independently. Bitmap policy is per vote.
pub fn verify_for(
    profile: &[u8],
    expected: [&[u8]; 2],
    pin: [bool; 2],
    public: [&[u8]; 2],
    packet: &[u8],
) -> bool {
    compact::verify_parent_for::<NativeParent>(
        profile,
        expected[0],
        pin[0],
        expected[1],
        pin[1],
        public[0],
        public[1],
        packet,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use proof::Program;

    #[test]
    fn relay_checks_both_children_before_assigning_a_parent() -> Result<()> {
        let (st, child) = equations::tests::pair()?;
        let public = wire::encode(&st);
        let mut changed = child.clone();
        changed[v5::HEADER] ^= 1;
        let short = &child[..child.len() - 1];
        for bad in [changed.as_slice(), short, &[]] {
            for packets in [[child.as_slice(), bad], [bad, child.as_slice()]] {
                assert!(!compact::check_children::<v5::Native>(
                    5,
                    1,
                    &[1, 1, 0, 0],
                    &public,
                    packets[0],
                    &public,
                    packets[1]
                ));
                let failure = prove([&public; 2], packets).unwrap_err();
                assert_eq!(failure.to_string(), "invalid child proof");
            }
        }
        Ok(())
    }

    #[test]
    fn verified_advice_replays_exactly_the_equation_tape() -> Result<()> {
        let (st, child) = equations::tests::pair()?;
        let got = advice(&st, &child)?;
        let data = v5::body(&child)?;
        let (ctx, tail) = v5::parse(&st, data)?;
        assert_eq!(got.prefix, &data[..data.len() - tail.len()]);
        assert_eq!(got.ctx.key, ctx.key);
        assert_eq!(got.ctx.seed, ctx.seed);
        assert_eq!(got.ctx.paths, ctx.paths);
        assert_eq!(got.tape, v5::read_equations(&ctx, tail)?);
        let mut wrong = st.clone();
        wrong.roster[0] ^= 1;
        assert!(advice(&wrong, &child).is_err());
        for i in [0, 8, v5::HEADER, child.len() - tail.len(), child.len() - 1] {
            let mut altered = child.clone();
            altered[i] ^= 1;
            assert!(advice(&st, &altered).is_err(), "changed byte {i}");
        }
        Ok(())
    }

    #[test]
    fn complete_pair_without_child_data_at_verifier() -> Result<()> {
        let (st, child) = equations::tests::pair()?;
        let public = wire::encode(&st);
        let now = Instant::now();
        let packet = prove([&public; 2], [&child; 2])?;
        let elapsed = now.elapsed();
        let check = Instant::now();
        assert!(verify(&PROFILE, [&public; 2], &packet));
        eprintln!(
            "full pair prove={elapsed:?} verify={:?} bytes={}",
            check.elapsed(),
            packet.len()
        );
        let mut wrong = public;
        wrong[4] ^= 1;
        assert!(!verify(&PROFILE, [&public, &wrong], &packet));
        assert!(!verify(&PROFILE, [&wrong, &public], &packet));
        assert!(!verify_for(
            &PROFILE,
            [&public, &wrong],
            [false; 2],
            [&public; 2],
            &packet
        ));
        assert!(!verify(&v5::MARKER, [&public; 2], &packet));
        assert!(!verify(&PROFILE, [&public; 2], &child));
        let mut altered = packet;
        altered[28] ^= 1;
        assert!(!verify(&PROFILE, [&public; 2], &altered));
        Ok(())
    }

    #[test]
    fn independent_builders_reproduce_serial_offsets_and_values() -> Result<()> {
        let (st, packet) = equations::tests::pair()?;
        compare_builders([st.clone(), st], [&packet; 2])
    }

    #[test]
    #[ignore = "requires the pinned v5 fixture directory"]
    fn independent_builders_match_for_mixed_signer_counts() -> Result<()> {
        let home = std::path::PathBuf::from(std::env::var("CROSSLINK_FULL_FIXTURES")?);
        let read = |name: &str| std::fs::read(home.join(name));
        let public = [read("s8.public")?, read("s256.public")?];
        let packets = [read("s8.v5")?, read("s256.v5")?];
        for [i, j] in [[0, 1], [1, 0]] {
            compare_builders(
                statements([&public[i], &public[j]])?,
                [&packets[i], &packets[j]],
            )?;
        }
        Ok(())
    }

    fn compare_builders(statements: [Statement; 2], packets: [&[u8]; 2]) -> Result<()> {
        let private = Pair {
            advice: Some([
                advice(&statements[0], packets[0])?,
                advice(&statements[1], packets[1])?,
            ]),
            statements: statements.clone(),
        };
        let public = Pair {
            statements,
            advice: None,
        };
        for (pair, mode) in [
            (&public, arith::Mode::Count),
            (&private, arith::Mode::Witness),
        ] {
            let b = Builder::new(mode);
            pair.synthesize(&b, &mut Session::Prepare)?;
            let serial = b.finish()?;
            let joined = pair.prepare(mode)?;
            assert_eq!(joined.size, serial.size);
            assert_eq!(joined.uppers, serial.uppers);
            assert_eq!(joined.calls, serial.calls);
            assert_eq!(joined.words, serial.words);
            assert_eq!(joined.blocks, serial.blocks);
            assert_eq!(joined.tables.len(), serial.tables.len());
            for (a, b) in joined.tables.iter().zip(&serial.tables) {
                assert_eq!(a.values, b.values);
                assert_eq!(a.rows.len(), b.rows.len());
                for (x, y) in a.rows.iter().zip(&b.rows) {
                    assert_eq!(x, y);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn normalized_constraints_reject_changes_without_relay_screening() -> Result<()> {
        let (st, packet) = equations::tests::pair()?;
        let checked = advice(&st, &packet)?;
        let make = || -> Result<Pair<'_>> {
            Ok(Pair {
                statements: [st.clone(), st.clone()],
                advice: Some([advice(&st, &packet)?, advice(&st, &packet)?]),
            })
        };
        let honest = make()?;
        let size = proof::prepare(&honest, arith::Mode::Witness)?.size;
        let public = Pair {
            statements: [st.clone(), st.clone()],
            advice: None,
        };
        assert_eq!(proof::prepare(&public, arith::Mode::Count)?.size, size);
        let mut changed_prefix = checked.prefix.to_vec();
        let end = changed_prefix.len() - 1;
        changed_prefix[end] ^= 1;
        for i in 0..2 {
            for test in 0..20 {
                let mut pair = make()?;
                let a = &mut pair.advice.as_mut().unwrap()[i];
                let tape = &mut a.tape;
                match test {
                    0 => a.prefix = &changed_prefix,
                    1 => tape.scalars[0].c0 ^= 1,
                    2 => tape.scalars[0].c2 ^= 1,
                    3 => tape.scalars.last_mut().unwrap().c1 ^= 1,
                    4 => tape.openings[0][0].siblings[0][30] ^= 1,
                    5 => tape.openings[0][0].leaf.last_mut().unwrap().0 ^= 1,
                    6 => tape.openings.last_mut().unwrap()[0].leaf[1].0 ^= 1,
                    7 => {
                        tape.openings[1].pop();
                    }
                    8 => {
                        tape.scalars.push(verifier::E::ZERO);
                    }
                    9 => a.ctx.seed.0[0] ^= 1,
                    10 => a.ctx.key[1] ^= 1,
                    11 => a.ctx.paths[0].messages[1][1] ^= 1,
                    12 => a.ctx.paths.clear(),
                    13 => a.ctx.paths.push(a.ctx.paths[0]),
                    14 => a.ctx.paths[0].finalizer[3] ^= 1,
                    15 => a.ctx.paths[0].p[3] ^= 1 << 63,
                    16 => a.ctx.paths[0].salt[2] ^= 1,
                    17 => a.ctx.paths[0].root[1] ^= 1,
                    18 => a.ctx.paths[0].pk[2] ^= 1,
                    _ => {
                        tape.scalars.pop();
                    }
                }
                assert!(
                    proof::prepare(&pair, arith::Mode::Witness).is_err(),
                    "accepted altered advice in child {i}, case {test}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn malformed_parent_or_wrong_context_is_rejected() -> Result<()> {
        let (st, packet) = equations::tests::pair()?;
        let public = wire::encode(&st);
        let other = [0u8; 238];
        assert!(prove([&public, &other], [&packet; 2]).is_err());
        let mut bad = packet.clone();
        bad.push(0);
        assert!(prove([&public; 2], [&bad, &packet]).is_err());
        let good = prove([&public; 2], [&packet; 2])?;
        let mut expected = public;
        expected[78] ^= 1;
        assert!(verify_for(
            &PROFILE,
            [&expected, &public],
            [false, true],
            [&public; 2],
            &good
        ));
        assert!(!verify_for(
            &PROFILE,
            [&expected, &public],
            [true, false],
            [&public; 2],
            &good
        ));
        assert!(!verify(&PROFILE, [&public, &public[..237]], &good));
        for i in [0, 7, 8, 9, 10, 11, 12, good.len() / 2, good.len() - 1] {
            let mut buf = good.clone();
            buf[i] ^= 1;
            assert!(!verify(&PROFILE, [&public; 2], &buf));
        }
        for n in [0, PROFILE.len(), PROFILE.len() + 1, good.len() - 1] {
            assert!(!verify(&PROFILE, [&public; 2], &good[..n]));
        }
        let mut extra = good;
        extra.push(0);
        assert!(!verify(&PROFILE, [&public; 2], &extra));
        extra.resize(LIMIT + 1, 0);
        assert!(!verify(&PROFILE, [&public; 2], &extra));
        Ok(())
    }

    struct Example {
        private: Option<u64>,
        expected: u64,
    }
    impl Program for Example {
        fn synthesize(&self, b: &Builder, s: &mut Session<'_, '_>) -> Result<()> {
            let v: W<'_> = b.word(self.private.unwrap_or_default());
            assert_eq!(v.base(), self.private.unwrap_or_default());
            assert_eq!(v.value(), F::new(v.base(), 0, 0));
            assert!(std::ptr::eq(v.builder(), b));
            let f = b.element(F::new(1, 2, 3));
            let mut input = std::array::from_fn(|j| b.num(j as u64 * 37 + 3));
            input[3] = v;
            input[13] = b.num(64 | (27 << 32));
            let hash = b.compress(input);
            let x = ((f + v) * hash[7] + hash[0] + b.k(F::new(3, 4, 5))).pin();
            let bit = b.bit(true);
            s.flush(b)?;
            let mut next = input;
            next[..4].copy_from_slice(&hash[4..]);
            let y = b.compress(next);
            assert_eq!(b.size().calls, 2);
            let l = hash[3] + hash[7] + y[1] + y[6] + v;
            l.equal(b.num(self.expected));
            (x + x * bit).is_zero();
            y[0].nonzero();
            s.flush(b)
        }
    }

    #[test]
    fn stacked_arithmetic_and_xof() -> Result<()> {
        let private = 98765u64;
        let mut input: [u64; 14] = std::array::from_fn(|j| j as u64 * 37 + 3);
        input[3] = private;
        input[13] = 64 | (27 << 32);
        let eval = |i: [u64; 14]| -> [u64; 8] {
            let input = std::array::from_fn(|j| (i[j / 2] >> (32 * (j % 2))) as u32);
            let out = engine::compress_xof(&input);
            std::array::from_fn(|j| out[2 * j] as u64 | ((out[2 * j + 1] as u64) << 32))
        };
        let h = eval(input);
        input[..4].copy_from_slice(&h[4..]);
        let g = eval(input);
        let expected = h[3] ^ h[7] ^ g[1] ^ g[6] ^ private;
        let iv = Digest([12; 32]);
        let seed = Digest([17; 32]);
        let p = Example {
            private: Some(private),
            expected,
        };
        let v = Example {
            private: None,
            expected,
        };
        let bad = Example {
            private: None,
            expected: expected ^ 1,
        };
        let proof = proof::prove(&p, iv, seed)?;
        proof::verify(&v, iv, seed, &proof)?;
        assert!(proof::verify(&bad, iv, seed, &proof).is_err());
        assert!(proof::verify(&v, seed, iv, &proof).is_err());
        assert!(
            proof::prove(
                &Example {
                    private: Some(private ^ 1),
                    expected
                },
                iv,
                seed
            )
            .is_err()
        );
        for i in [0, proof.len() / 2, proof.len() - 1] {
            let mut altered = proof.clone();
            altered[i] ^= 1;
            assert!(proof::verify(&v, iv, seed, &altered).is_err());
        }
        assert!(proof::verify(&v, iv, seed, &proof[..proof.len() - 1]).is_err());
        let mut extended = proof;
        extended.push(0);
        assert!(proof::verify(&v, iv, seed, &extended).is_err());
        Ok(())
    }
}
