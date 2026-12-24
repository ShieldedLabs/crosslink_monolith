//! Local command boundary with distinct public groups and no live sessions,
//! finalizer addresses, kills or allow-list. All requests are eligible.
//! One reservation per key, including the time spent waiting for handoff.
//! Order is first request, with no preference for configured keys here.

#[derive(Default, Debug)]
pub struct Dials {
    // (key, reservation time, still waiting for handoff)
    active: Vec<(usize, u64, bool)>,
}

impl Dials {
    pub fn fail(&mut self, key: usize) {
        self.active.retain(|&(k, _, _)| k != key);
    }

    pub fn service(&mut self, at: u64, requests: &[usize], slots: usize, full: bool) -> Vec<usize> {
        self.active.retain(|&(_, start, _)| at < start + 60);
        for &key in requests {
            if self.active.len() < slots && !self.active.iter().any(|x| x.0 == key) {
                self.active.push((key, at, true));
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
