//! Local command boundary with distinct public groups and no live sessions,
//! finalizer addresses, kills or allow-list. All requests are eligible.
//! One reservation per key, including the time spent waiting for handoff.
//! Replace only seed positions by the cyclic order following the last grant.
//! Ordinary requests remain in place. A blocked command still owns its reservation.

#[derive(Default, Debug)]
pub struct Dials {
    // (key, reservation time, still waiting for handoff)
    active: Vec<(usize, u64, bool)>,
    ring: Vec<usize>,
}

impl Dials {
    pub fn configured(keys: &[usize]) -> Self {
        let mut model = Self::default();
        for &key in keys {
            if !model.ring.contains(&key) {
                model.ring.push(key);
            }
        }
        model
    }

    pub fn fail(&mut self, key: usize) {
        self.active.retain(|&(k, _, _)| k != key);
    }

    pub fn service(&mut self, at: u64, requests: &[usize], slots: usize, full: bool) -> Vec<usize> {
        self.active.retain(|&(_, start, _)| at < start + 60);
        let mut cyclic = self
            .ring
            .iter()
            .flat_map(|&key| requests.iter().copied().filter(move |&i| i == key))
            .collect::<Vec<_>>()
            .into_iter();
        for &original in requests {
            let key = if self.ring.contains(&original) {
                cyclic.next().unwrap()
            } else {
                original
            };
            if self.active.len() < slots && !self.active.iter().any(|x| x.0 == key) {
                self.active.push((key, at, true));
                if let Some(i) = self.ring.iter().position(|&k| k == key) {
                    self.ring.rotate_left(i + 1);
                }
            }
        }
        if full {
            return Vec::new();
        }
        let commands = self.waiting();
        for item in &mut self.active {
            item.2 = false;
        }
        commands
    }

    pub fn waiting(&self) -> Vec<usize> {
        self.active.iter().filter(|x| x.2).map(|x| x.0).collect()
    }

    pub fn reserved(&self) -> Vec<usize> {
        self.active.iter().map(|x| x.0).collect()
    }
}
