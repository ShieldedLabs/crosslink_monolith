//! Invert Shared::pack once per public template. An entry names the
//! destination of the *first* occurrence of an operand. Later occurrences
//! still participate in the arithmetic, but have no assignment to store.
use super::*;
use std::ops::Range;
use std::sync::Arc;

const SKIP: u16 = u16::MAX;

#[derive(Debug, PartialEq)]
pub(in super::super) struct Emission {
    destinations: Vec<[u16; 2]>,
    wide: usize,
    small: usize,
    duplicate: [bool; 2],
    dots: Vec<Range<usize>>,
}

impl Emission {
    pub fn compile(
        shared: &Shared,
        tape: &Tape,
        group: Group,
        widths: &[usize],
    ) -> Option<Arc<Self>> {
        let n = shared.gates.len();
        let wide = shared.picks.len();
        let small = shared.small.len();
        if group.rows != 1024
            || group.gates != n + group.narrow + group.bits
            || wide + small > n
            || n > usize::from(SKIP) / 2
        {
            return None;
        }
        let dots = tape.extension_dots();
        if !dots.iter().map(Range::len).eq(widths.iter().copied())
            || dots.last().is_some_and(|r| r.end > n)
        {
            return None;
        }
        let mut destinations = vec![[SKIP; 2]; n];
        let mut duplicate = [false; 2];
        for (kind, list) in [&shared.picks, &shared.small].into_iter().enumerate() {
            let indices = list.as_flattened();
            for (k, &pos) in indices.iter().enumerate() {
                let slot = destinations.as_flattened_mut().get_mut(usize::from(pos))?;
                if *slot != SKIP {
                    // Shared pads each odd coordinate count with its last pick.
                    if k + 1 != indices.len() || k == 0 || indices[k - 1] != pos {
                        return None;
                    }
                    duplicate[kind] = true;
                } else {
                    *slot = (k + kind * 2 * wide) as u16;
                }
            }
        }
        Some(Arc::new(Self {
            destinations,
            wide,
            small,
            duplicate,
            dots,
        }))
    }
}

impl Products {
    pub fn begin_emission(&mut self, plan: &Arc<Emission>, g: Group, index: usize, packed: usize) {
        let mut reserve = g.ext_capacity(index, packed) - plan.destinations.len();
        if index < g.rows / 2 {
            reserve += plan.small;
        }
        self.ext.reserve_exact(plan.wide + reserve);
        self.ext.resize(plan.wide, [F::ZERO; 2]);
        self.translated.resize(plan.small, [0; 2]);
        self.emission = Some((Arc::clone(plan), 0));
    }

    pub fn finish_emission(&mut self) -> Result<()> {
        if let Some((plan, count)) = self.emission.take() {
            ensure!(
                count == plan.destinations.len(),
                "incomplete extension emission"
            );
            if plan.duplicate[0] {
                let last = self.ext.last_mut().unwrap();
                last[1] = last[0];
            }
            if plan.duplicate[1] {
                let last = self.translated.last_mut().unwrap();
                last[1] = last[0];
            }
        }
        Ok(())
    }

    #[inline(always)]
    pub fn ext_count(&self) -> usize {
        if DIRECT && let Some((_, count)) = &self.emission {
            *count
        } else {
            self.ext.len()
        }
    }

    // WOTS and the final expressions issue extension gates in wire order.
    #[inline(always)]
    pub fn push_ext(&mut self, pair: [F; 2]) {
        if (DIRECT || cfg!(test))
            && let Some((plan, count)) = &mut self.emission
        {
            let dst = plan.destinations[*count];
            *count += 1;
            self.scatter(dst, pair);
        } else {
            self.ext.push(pair);
        }
    }

    // Dots accumulate interleaved. Their ranges come from the verifier's
    // template. Advance the logical gate count only when a dot is published.
    pub fn dot_range(&self, index: usize) -> Option<Range<usize>> {
        if !DIRECT {
            return None;
        }
        self.emission
            .as_ref()
            .map(|(plan, _)| plan.dots[index].clone())
    }

    #[inline(always)]
    pub fn emit_term(&mut self, i: usize, pair: [F; 2]) {
        self.scatter(self.emission.as_ref().unwrap().0.destinations[i], pair);
    }

    pub fn publish_dot(&mut self, range: &Range<usize>, n: usize) {
        let (_, count) = self.emission.as_mut().unwrap();
        assert!(range.is_empty());
        assert_eq!(*count + n, range.end);
        *count = range.end;
    }

    #[inline(always)]
    fn scatter(&mut self, dst: [u16; 2], pair: [F; 2]) {
        let wide = self.ext.as_flattened_mut();
        for (k, v) in dst.into_iter().zip(pair) {
            if usize::from(k) < wide.len() {
                wide[usize::from(k)] = v;
            } else if k != SKIP {
                self.translated.as_flattened_mut()[usize::from(k) - wide.len()] = (v.c0 & 1) as u8;
            }
        }
    }
}
