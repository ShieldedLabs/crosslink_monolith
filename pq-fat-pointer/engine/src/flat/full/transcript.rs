//! Normalized private transcript. The public child shape fixes the read
//! schedule. A digest has exactly four words, and a nonce has one free word.
//! Their zero limbs are constants. The front and back byte counts bound
//! an actual serialized standalone witness including shared paths.
use super::*;
use hash::H;

pub(super) struct Reader<'a, 'p> {
    pub b: &'a Builder,
    raw: Option<&'p verifier::Read>,
    pos: usize,
    level: usize,
    valid: bool,
    cv: H<'a>,
    pending: Vec<H<'a>>,
    ground: Option<[W<'a>; 3]>,
    bound: usize,
}

impl<'a, 'p> Reader<'a, 'p> {
    pub fn new(
        b: &'a Builder,
        raw: Option<&'p verifier::Read>,
        seed: H<'a>,
        prefix: usize,
    ) -> Self {
        let iv = hash::constant(b, &v5::iv().0);
        let cv = hash::low(hash::keyed(&proof_hash::INIT, &[hash::pair(iv, seed)]));
        Self {
            b,
            raw,
            pos: 0,
            level: 0,
            valid: true,
            cv,
            pending: Vec::with_capacity(4),
            ground: None,
            bound: v5::HEADER + prefix,
        }
    }

    fn squeeze(&mut self) -> H<'a> {
        let mut blocks = [[self.b.zero(); 8]; 3];
        blocks[0][..4].copy_from_slice(&self.cv);
        for (i, x) in self.pending.iter().enumerate() {
            let off = 4 * ((i + 1) % 2);
            blocks[(i + 1) / 2][off..off + 4].copy_from_slice(x);
        }
        let y = hash::keyed(&proof_hash::STEP, &blocks[..=self.pending.len() / 2]);
        self.cv = *y.last_chunk().unwrap();
        self.pending.clear();
        hash::low(y)
    }

    fn observe(&mut self, width: usize, tag: u64) -> [W<'a>; 3] {
        assert!(self.ground.is_none());
        if self.pending.len() == 4 {
            self.squeeze();
        }
        let mut val = [0; 3];
        if let Some(r) = self.raw {
            if let Some(&x) = r.scalars.get(self.pos) {
                val = from_scalar(x).to_limbs();
                self.valid &= val[width..].iter().all(|&w| w == 0);
            } else {
                self.valid = false;
            }
        }
        self.pos += 1;
        let [x, y, z] = std::array::from_fn(|i| {
            if i < width {
                self.b.word(val[i])
            } else {
                self.b.zero()
            }
        });
        self.pending.push([x, y, z, self.b.num(tag)]);
        [x, y, z]
    }

    pub fn scalar(&mut self) -> W<'a> {
        self.bound += 24;
        self.b.scalar(self.observe(3, 1))
    }

    pub fn scalars(&mut self, n: usize) -> Vec<W<'a>> {
        (0..n).map(|_| self.scalar()).collect()
    }

    pub fn digest(&mut self) -> H<'a> {
        self.bound += 32;
        let [a, b, _] = self.observe(2, 1);
        let [c, d, _] = self.observe(2, 1);
        [a, b, c, d]
    }

    fn squeeze_challenge(&mut self) -> ([W<'a>; 3], W<'a>) {
        let [a, b, c, d] = self.squeeze();
        ([a + d, b + d, c], d)
    }

    fn challenge(&mut self) -> [W<'a>; 3] {
        self.ground
            .take()
            .unwrap_or_else(|| self.squeeze_challenge().0)
    }
    pub fn sample(&mut self) -> W<'a> {
        self.b.scalar(self.challenge())
    }

    pub fn samples(&mut self, n: usize) -> Vec<W<'a>> {
        (0..n).map(|_| self.sample()).collect()
    }

    /// The draw checking the nonce is also the first query draw.
    pub fn grind(&mut self) {
        self.bound += 24;
        self.observe(1, 4);
        let (sample, d) = self.squeeze_challenge();
        let bits = d.bits::<64>();
        self.b
            .pack(&bits[..verifier::QUERY_GRINDING_BITS as usize])
            .is_zero();
        self.ground = Some(sample);
    }

    pub fn queries(&mut self, depth: usize, n: usize) -> Vec<W<'a>> {
        assert!((1..64).contains(&depth));
        let mut out = Vec::with_capacity(n);
        while out.len() < n {
            let bits = self.challenge().map(|x| x.bits::<64>());
            for chunk in bits.as_flattened().chunks_exact(depth).take(n - out.len()) {
                out.push(self.b.pack(chunk));
            }
        }
        out
    }

    pub fn openings(
        &mut self,
        n: usize,
        words: usize,
        depth: usize,
    ) -> Result<Option<&'p [verifier::MerklePath]>> {
        // Even with no deduplication, a full path for every occurrence fits.
        self.bound += n * (words * 8 + depth * 32);
        let i = self.level;
        self.level += 1;
        match self.raw {
            None => Ok(None),
            Some(r) => {
                let paths = r
                    .openings
                    .get(i)
                    .ok_or_else(|| anyhow::anyhow!("missing child level"))?;
                ensure!(paths.len() == n, "missing child query");
                Ok(Some(paths))
            }
        }
    }

    pub fn finish(self) -> Result<()> {
        ensure!(
            self.valid && self.ground.is_none(),
            "malformed private transcript"
        );
        ensure!(
            self.raw
                .is_none_or(|r| self.pos == r.scalars.len() && self.level == r.openings.len()),
            "extra child data"
        );
        ensure!(
            self.bound <= MAX_BYTES,
            "normalized child exceeds standalone cap"
        );
        Ok(())
    }

    pub fn reduce(&mut self, n: usize, mut claim: W<'a>) -> (Vec<W<'a>>, W<'a>) {
        let mut point = Vec::with_capacity(n);
        for _ in 0..n {
            let a = self.scalar();
            let c = self.scalar();
            let x = self.sample();
            claim = a + x * (claim + c + x * c);
            point.push(x);
        }
        (point, claim)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_frame_lengths_match_native_and_digest_halves() -> Result<()> {
        let mut bytes = vec![];
        for i in 0..1640usize {
            bytes.push((71 * i + 13) as u8);
        }
        let seed = Digest([0x6d; 32]);
        let mut t = Transcript::new(&bytes, v5::iv(), seed, true);
        let mut known = vec![];
        for n in 0..=9 {
            t.next_scalars(n)?;
            known.push(t.sample());
            t.next_digest()?;
            known.push(t.sample());
        }
        t.next_scalars(10)?;
        let advice = t.finish()?;
        let b = Builder::new(arith::Mode::Witness);
        let mut r = Reader::new(&b, Some(&advice), hash::constant(&b, &seed.0), 0);
        for n in 0..=9 {
            r.scalars(n);
            assert_eq!(r.sample().value(), from_scalar(known[2 * n]));
            r.digest();
            assert_eq!(r.sample().value(), from_scalar(known[2 * n + 1]));
        }
        r.scalars(10);
        r.finish()
    }
}
