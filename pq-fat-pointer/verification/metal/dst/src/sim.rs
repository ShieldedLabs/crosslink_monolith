//! The state machine: memory, registry, command queue, scheduler and invariants.
//!
//! Everything here is a MODEL. Line references are to the sources at dev e4003a047 under
//! `pq-fat-pointer/`. The Metal guarantees assumed are listed in README.md.
use std::collections::{BTreeMap, VecDeque};

/// The choices that drive one run: drawn from a seed, or replayed from a list.
/// Choice 0 is always the benign default (no failure, no extra interleaving), so
/// that shrinking a schedule toward zeros removes events.
pub struct Choices {
    state: Option<u64>,
    replay: Vec<u32>,
    pos: usize,
    pub log: Vec<u32>,
}

impl Choices {
    pub fn seeded(seed: u64) -> Self {
        Self { state: Some(seed), replay: Vec::new(), pos: 0, log: Vec::new() }
    }
    pub fn replay(list: &[u32]) -> Self {
        Self { state: None, replay: list.to_vec(), pos: 0, log: Vec::new() }
    }
    fn next(&mut self) -> u64 {
        // splitmix64: fixed arithmetic, the same on every platform.
        let s = self.state.as_mut().unwrap();
        *s = s.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = *s;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// A value below `n`. A replay past its end answers 0.
    pub fn choose(&mut self, n: u32) -> u32 {
        assert!(n >= 1);
        let v = if self.state.is_some() {
            (self.next() % u64::from(n)) as u32
        } else {
            let v = self.replay.get(self.pos).copied().unwrap_or(0) % n;
            self.pos += 1;
            v
        };
        self.log.push(v);
        v
    }
    /// True once in `n` on average; false for choice 0.
    pub fn rarely(&mut self, n: u32) -> bool {
        self.choose(n) == 1
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Inv {
    /// A consumer reads a range whose last writer has not completed, or that was never written.
    I1,
    /// Concurrent writers overlap, or a reader overlaps a concurrent writer.
    I2,
    /// Output of a failed GPU command is consumed as if valid.
    I3,
    /// A fallback reads inputs a GPU attempt may have overwritten.
    I4,
    /// Registered memory freed, or a stale registration located.
    I5,
    /// A success leaves required output unwritten (coverage), or uses an invalid buffer.
    I6,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cell {
    Uninit,
    /// Written by CPU code.
    Cpu,
    /// Named in the write set of a committed command that has not completed.
    Pending(usize),
    /// Written by a completed command.
    Gpu,
    /// Named in the write set of a failed command, or computed from such data: unknown contents.
    Garbage,
}

pub struct Region {
    pub name: &'static str,
    pub base: u64,
    pub cells: Vec<Cell>,
    pub freed: bool,
    /// False for a buffer whose allocation failed and was not checked.
    pub valid: bool,
}

/// Cells `lo..hi` of a region.
pub type Range = (usize, usize, usize);

pub struct Encoder {
    pub name: &'static str,
    pub reads: Vec<Range>,
    pub writes: Vec<Range>,
    /// NTT passes: the layers this encoder runs, for the coverage check.
    pub layers: Option<(usize, usize)>,
}

pub struct Command {
    pub encoders: Vec<Encoder>,
    pub done: bool,
    pub fails: bool,
    pub failed: bool,
}

pub enum Op {
    Read(Range),
    Write(Range),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// The GPU path reported success to its caller.
    Gpu,
    /// The host declined before any dispatch and the CPU path ran.
    Fallback,
    /// The host detected a failure and returned an error (only in the corrected models).
    HostError,
    /// The host panicked: `Some(None) => panic!` at native-blake3/src/sumcheck.rs:1384.
    Abort,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Host {
    /// The code as written: command status and buffer allocation are never inspected.
    AsWritten,
    /// HYPOTHETICAL, not existing code: status and allocation are inspected and a failure
    /// is reported through the existing signature (`None`), so existing fallbacks run.
    StatusChecked,
    /// HYPOTHETICAL, not existing code: as above, but a detected failure is an error for
    /// the whole proof; no fallback runs after a dispatch was committed.
    FailureIsError,
    /// Checked buffers and completions, rebuild affected outputs from immutable inputs.
    Recover,
}

pub struct Sim {
    pub ch: Choices,
    pub host: Host,
    pub regions: Vec<Region>,
    /// Base address to (region, cells): lib.rs:179-212, a BTreeMap keyed by base.
    pub registry: BTreeMap<u64, (usize, usize)>,
    pub commands: Vec<Command>,
    next_done: usize,
    background: Vec<VecDeque<Op>>,
    pub violations: Vec<(Inv, String)>,
    pub trace: Vec<String>,
    free_bases: Vec<u64>,
    next_base: u64,
    budget: usize,
    pub device: Option<bool>,
    pub ntt_kernels: Option<bool>,
    pub sum_kernels: Option<bool>,
    /// NTT coverage: how many times each layer ran.
    pub layers_run: Vec<u32>,
    /// Some consumed value was not what the reference computes.
    pub tainted: bool,
}

impl Sim {
    pub fn new(ch: Choices, host: Host, steps: usize) -> Self {
        Self {
            ch,
            host,
            regions: Vec::new(),
            registry: BTreeMap::new(),
            commands: Vec::new(),
            next_done: 0,
            background: Vec::new(),
            violations: Vec::new(),
            trace: Vec::new(),
            free_bases: Vec::new(),
            next_base: 0x1_0000,
            budget: steps,
            device: None,
            ntt_kernels: None,
            sum_kernels: None,
            layers_run: Vec::new(),
            tainted: false,
        }
    }

    pub fn violate(&mut self, inv: Inv, what: String) {
        self.trace.push(format!("VIOLATION {inv:?}: {what}"));
        self.violations.push((inv, what));
        self.tainted = true;
    }

    fn note(&mut self, s: String) {
        self.trace.push(s);
    }

    // ---- memory -----------------------------------------------------------------

    /// Host memory. A freed base may be handed out again (address reuse).
    pub fn alloc(&mut self, name: &'static str, cells: usize) -> usize {
        let base = if !self.free_bases.is_empty() && self.ch.choose(2) == 1 {
            self.free_bases.pop().unwrap()
        } else {
            self.next_base += 0x1_0000;
            self.next_base
        };
        self.regions.push(Region { name, base, cells: vec![Cell::Uninit; cells], freed: false, valid: true });
        self.note(format!("alloc {name} at {base:#x}"));
        self.regions.len() - 1
    }

    /// `device.new_buffer*`: metal-rs returns the object without a nil check
    /// (metal 0.33 device.rs:1934-1939), and no caller checks it. A failed allocation
    /// is an invalid buffer in the as-written model; the corrected models see it.
    pub fn new_buffer(&mut self, name: &'static str, cells: usize, init: Cell) -> Option<usize> {
        let r = self.alloc(name, cells);
        self.regions[r].cells = vec![init; cells];
        if self.ch.rarely(24) {
            self.note(format!("allocation of {name} fails"));
            if self.host != Host::AsWritten {
                self.regions[r].freed = true;
                return None;
            }
            self.regions[r].valid = false;
        }
        Some(r)
    }

    /// lib.rs:440-453 and 179-192: a no-copy buffer over caller memory, keyed by base.
    pub fn register(&mut self, r: usize) {
        let (base, cells) = (self.regions[r].base, self.regions[r].cells.len());
        self.registry.insert(base, (r, cells));
        self.note(format!("register {}", self.regions[r].name));
    }

    /// lib.rs:194-196, 455-462.
    pub fn release(&mut self, r: usize) {
        let base = self.regions[r].base;
        self.registry.remove(&base);
        self.note(format!("release {}", self.regions[r].name));
    }

    pub fn free(&mut self, r: usize) {
        let base = self.regions[r].base;
        if self.registry.get(&base).is_some_and(|e| e.0 == r) {
            self.violate(Inv::I5, format!("{} freed while registered", self.regions[r].name));
        }
        for c in self.next_done..self.commands.len() {
            let uses = self.commands[c].encoders.iter().any(|e| e.reads.iter().chain(&e.writes).any(|x| x.0 == r));
            if uses {
                self.violate(Inv::I5, format!("{} freed with command {c} in flight", self.regions[r].name));
            }
        }
        self.regions[r].freed = true;
        self.free_bases.push(base);
        self.note(format!("free {}", self.regions[r].name));
    }

    /// lib.rs:207-212: the registration with the greatest base at or below the slice.
    pub fn locate(&mut self, r: usize) -> bool {
        let base = self.regions[r].base;
        let cells = self.regions[r].cells.len();
        let Some((&b, &(owner, len))) = self.registry.range(..=base).next_back() else { return false };
        if !(b == base && cells <= len) {
            return false;
        }
        if owner != r || self.regions[owner].freed {
            self.violate(Inv::I5, format!("locate({}) found the stale registration of {}", self.regions[r].name, self.regions[owner].name));
        }
        true
    }

    // ---- CPU accesses -----------------------------------------------------------

    pub fn cpu_read(&mut self, range: Range, who: &str) {
        let (r, lo, hi) = range;
        if self.regions[r].freed {
            self.violate(Inv::I5, format!("{who} reads freed {}", self.regions[r].name));
            return;
        }
        if !self.regions[r].valid {
            self.violate(Inv::I6, format!("{who} reads the contents of {}, whose allocation failed unchecked", self.regions[r].name));
            return;
        }
        for i in lo..hi {
            let name = self.regions[r].name;
            match self.regions[r].cells[i] {
                Cell::Pending(c) => self.violate(Inv::I1, format!("{who} reads {name}[{i}] before command {c} completed")),
                Cell::Uninit => self.violate(Inv::I1, format!("{who} reads {name}[{i}], never written")),
                Cell::Garbage => self.violate(Inv::I3, format!("{who} consumes {name}[{i}], output of a failed command")),
                Cell::Cpu | Cell::Gpu => continue,
            }
            return;
        }
    }

    /// A fallback's read of its inputs: they must be what the CPU wrote, or the output
    /// of a GPU command that completed without error (a finished GPU transpose of the
    /// message is as good as the CPU's).
    pub fn fallback_read(&mut self, range: Range, who: &str) {
        let (r, lo, hi) = range;
        for i in lo..hi {
            if !matches!(self.regions[r].cells[i], Cell::Cpu | Cell::Gpu) {
                let name = self.regions[r].name;
                let state = self.regions[r].cells[i];
                self.violate(Inv::I4, format!("{who} falls back on {name}[{i}], which a GPU attempt may have overwritten ({state:?})"));
                return;
            }
        }
    }

    pub fn cpu_write(&mut self, range: Range, who: &str) {
        let (r, lo, hi) = range;
        if !self.regions[r].valid {
            self.violate(Inv::I6, format!("{who} writes through {}, whose allocation failed unchecked", self.regions[r].name));
            return;
        }
        for c in self.next_done..self.commands.len() {
            let overlap = |x: &Range| x.0 == r && x.1 < hi && lo < x.2;
            let cmd = &self.commands[c];
            if cmd.encoders.iter().any(|e| e.reads.iter().chain(&e.writes).any(overlap)) {
                let name = self.regions[r].name;
                self.violate(Inv::I2, format!("{who} writes {name}[{lo}..{hi}] while command {c} uses it"));
                break;
            }
        }
        for i in lo..hi {
            self.regions[r].cells[i] = Cell::Cpu;
        }
    }

    // ---- the command queue ------------------------------------------------------

    /// `command.commit()`. Returns the command's index.
    pub fn commit(&mut self, encoders: Vec<Encoder>) -> usize {
        let id = self.commands.len();
        let invalid: Vec<String> = encoders
            .iter()
            .flat_map(|e| e.reads.iter().chain(&e.writes).map(move |x| (e.name, x.0)))
            .filter(|&(_, r)| !self.regions[r].valid)
            .map(|(e, r)| format!("encoder {e} binds {}, whose allocation failed unchecked", self.regions[r].name))
            .collect();
        for what in invalid {
            self.violate(Inv::I6, what);
        }
        for e in &encoders {
            for &(r, lo, hi) in &e.writes {
                for i in lo..hi {
                    self.regions[r].cells[i] = Cell::Pending(id);
                }
            }
        }
        let fails = self.ch.rarely(16);
        self.note(format!("commit {id}: {}{}", encoders.iter().map(|e| e.name).collect::<Vec<_>>().join(", "), if fails { " (will fail)" } else { "" }));
        self.commands.push(Command { encoders, done: false, fails, failed: false });
        self.sched();
        id
    }

    /// The GPU finishes its oldest command. MODELED GUARANTEE: one serial queue
    /// executes command buffers in commit order, and encoders in encoding order.
    /// A failed command leaves every range in its write sets with unknown contents;
    /// later commands still run, on whatever they read.
    fn gpu_step(&mut self) {
        let c = self.next_done;
        if c >= self.commands.len() {
            return;
        }
        let fails = self.commands[c].fails;
        for e in 0..self.commands[c].encoders.len() {
            let mut dirty = fails;
            let reads = self.commands[c].encoders[e].reads.clone();
            for (r, lo, hi) in reads {
                for i in lo..hi {
                    match self.regions[r].cells[i] {
                        Cell::Garbage => dirty = true,
                        Cell::Uninit if self.regions[r].valid => {
                            let (name, enc) = (self.regions[r].name, self.commands[c].encoders[e].name);
                            self.violate(Inv::I1, format!("encoder {enc} reads {name}[{i}], never written"));
                            dirty = true;
                        }
                        Cell::Pending(p) if p != c => {
                            let (name, enc) = (self.regions[r].name, self.commands[c].encoders[e].name);
                            self.violate(Inv::I1, format!("encoder {enc} reads {name}[{i}] pending under command {p}"));
                            dirty = true;
                        }
                        _ => {}
                    }
                    if !self.regions[r].valid {
                        dirty = true;
                    }
                }
            }
            if let Some((a, b)) = self.commands[c].encoders[e].layers {
                // NttCompose.plan_layers: the passes run layers start..log_d once, in order.
                if !fails {
                    for l in a..b {
                        self.layers_run[l] += 1;
                    }
                }
            }
            let writes = self.commands[c].encoders[e].writes.clone();
            for (r, lo, hi) in writes {
                for i in lo..hi {
                    self.regions[r].cells[i] = if dirty || !self.regions[r].valid { Cell::Garbage } else { Cell::Gpu };
                }
            }
        }
        self.commands[c].done = true;
        self.commands[c].failed = fails;
        self.next_done += 1;
        self.note(format!("command {c} {}", if fails { "fails" } else { "completes" }));
    }

    /// A scheduling point: the GPU and the background CPU actors may run.
    pub fn sched(&mut self) {
        while self.budget > 0 {
            self.budget -= 1;
            match self.ch.choose(3) {
                0 => break,
                1 => self.gpu_step(),
                _ => self.background_step(),
            }
        }
    }

    fn background_step(&mut self) {
        let live: Vec<usize> = (0..self.background.len()).filter(|&a| !self.background[a].is_empty()).collect();
        if live.is_empty() {
            return;
        }
        let a = live[self.ch.choose(live.len() as u32) as usize];
        match self.background[a].pop_front().unwrap() {
            Op::Read(r) => self.cpu_read(r, "a CPU worker"),
            Op::Write(r) => self.cpu_write(r, "a CPU worker"),
        }
    }

    /// Start a CPU actor that runs beside the caller (a scoped thread or pool task).
    pub fn spawn(&mut self, ops: Vec<Op>) {
        self.background.push(ops.into());
    }

    /// Join every background actor, the GPU running in between as the schedule says.
    pub fn join(&mut self) {
        while self.background.iter().any(|a| !a.is_empty()) {
            if self.ch.choose(2) == 1 {
                self.gpu_step();
            }
            self.background_step();
        }
        self.background.clear();
    }

    /// `wait_until_completed`: blocks until the command, so every earlier one, is done.
    /// Returns whether the host learns of a failure among `own` (the commands this
    /// call committed): never as written.
    pub fn wait(&mut self, id: usize, own: &[usize]) -> bool {
        while !self.commands[id].done {
            if self.budget > 0 && self.ch.choose(3) == 2 {
                self.budget -= 1;
                self.background_step();
            } else {
                self.gpu_step();
            }
        }
        self.host != Host::AsWritten && own.iter().any(|&c| self.commands[c].failed)
    }

    #[allow(dead_code)]
    pub fn first(&self) -> Option<Inv> {
        self.violations.first().map(|v| v.0)
    }
}

pub fn enc(name: &'static str, reads: Vec<Range>, writes: Vec<Range>) -> Encoder {
    Encoder { name, reads, writes, layers: None }
}
