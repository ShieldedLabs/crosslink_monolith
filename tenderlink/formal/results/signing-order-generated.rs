// Template only: production bodies are inserted unchanged by signing_order.py.
#![allow(dead_code)]
use std::cell::Cell;
type Id = [u8; 32];
type Round = u64;
type Result<T> = std::result::Result<T, Error>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Config,
    Inactive,
    Storage,
    Corrupt,
    Invalid,
    Stale,
    Exhausted,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoteKind {
    Enter,
    Prevote,
    Precommit,
}
impl VoteKind {
    fn index(self) -> usize {
        self as usize
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoteContent {
    pub height: u64,
    pub round: Round,
    pub kind: VoteKind,
    pub id: Option<Id>,
    pub signer: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    PreRound,
    Propose,
    Prevote,
    Precommit,
    Decided,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Vote { content: VoteContent } // signature bytes deliberately not modeled
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Descriptor {
    height: u64,
    round: Round,
    step: Step,
    intents: [Option<VoteContent>; 3],
    lock: Option<(Round, Id)>,
    evidence: u64, // opaque companion state carried by the mock full-image fence
}
#[derive(Clone, Copy)]
struct Faults {
    descriptor_at: u8, // 0=never, 1=first write, 2=second write
    full: bool,
    publication: bool,
    own: bool,
    sign: bool,
    uncertain_new: bool,
}
struct Audit {
    staged: Cell<Descriptor>,
    durable: Cell<Descriptor>,
    durable_own: Cell<[Option<Vote>; 3]>,
    tick: Cell<u16>,
    last_write: Cell<u16>,
    last_full: Cell<u16>,
    last_try: Cell<u16>,
    tries: Cell<u8>,
    signatures: Cell<u8>,
    inserts: Cell<u8>,
    publications: Cell<u8>,
    signed: Cell<Option<VoteContent>>,
    sign_fail: bool,
    me: usize,
}
impl Audit {
    fn new(d: Descriptor, me: usize, sign_fail: bool) -> Self {
        Self { staged: Cell::new(d), durable: Cell::new(d),
            durable_own: Cell::new([None; 3]), tick: Cell::new(0),
            last_write: Cell::new(0), last_full: Cell::new(0), last_try: Cell::new(0),
            tries: Cell::new(0), signatures: Cell::new(0), inserts: Cell::new(0),
            publications: Cell::new(0), signed: Cell::new(None), sign_fail, me }
    }
    fn event(&self) -> u16 { let n = self.tick.get() + 1; self.tick.set(n); n }
}
struct Config<'a> { audit: &'a Audit }
impl Vote {
    fn try_sign(c: &Config, _key: &(), intent: VoteContent) -> Result<Self> {
        let a = c.audit;
        a.last_try.set(a.event());
        a.tries.set(a.tries.get() + 1); // invocation counted even on signer failure
        assert!(a.last_full.get() > a.last_write.get(), "successful full fence after every staged write");
        assert!(a.last_full.get() < a.last_try.get(), "full fence precedes invocation");
        assert!(a.durable.get() == a.staged.get(), "complete mock descriptor image durable before signing");
        let d = a.durable.get();
        assert!(d.intents[intent.kind.index()] == Some(intent), "sign exact durable intent");
        assert!(intent.height == d.height && intent.round == d.round, "current height and round");
        assert!(intent.signer as usize == a.me && a.me != usize::MAX, "own validator only");
        a.signed.set(Some(intent));
        if a.sign_fail { return Err(Error::Invalid); }
        a.signatures.set(a.signatures.get() + 1);
        Ok(Self { content: intent })
    }
}
struct Store<'a> {
    d: Descriptor,
    own: [Option<Vote>; 3],
    c: Config<'a>,
    faults: Faults,
    descriptor_writes: u8,
}
impl Store<'_> {
    fn descriptor(&self) -> Option<&Descriptor> { Some(&self.d) }
    fn config(&self) -> Option<&Config> { Some(&self.c) }
    fn own(&self, k: VoteKind) -> Option<&Vote> { self.own[k.index()].as_ref() }
    fn write_descriptor(&mut self, d: &Descriptor) -> Result<()> {
        let a = self.c.audit;
        a.last_write.set(a.event());
        self.descriptor_writes += 1;
        if self.faults.descriptor_at == self.descriptor_writes {
            if self.faults.uncertain_new {
                self.d = *d; a.staged.set(*d); a.durable.set(*d);
            }
            return Err(Error::Storage);
        }
        self.d = *d;
        a.staged.set(*d);
        Ok(())
    }
    fn flush(&mut self) -> std::result::Result<(), ()> {
        let a = self.c.audit;
        let t = a.event();
        if self.faults.full {
            if self.faults.uncertain_new { a.durable.set(self.d); a.durable_own.set(self.own); }
            return Err(());
        }
        a.durable.set(self.d);
        a.durable_own.set(self.own);
        a.last_full.set(t);
        Ok(())
    }
    fn flush_publication(&mut self) -> std::result::Result<(), ()> {
        let a = self.c.audit;
        a.event();
        if self.faults.publication {
            if self.faults.uncertain_new { a.durable.set(self.d); a.durable_own.set(self.own); }
            return Err(());
        }
        a.durable.set(self.d); a.durable_own.set(self.own);
        Ok(()) // a publication barrier is NOT recorded as a full signing fence
    }
    fn write_own(&mut self, k: VoteKind, v: Vote) -> Result<()> {
        let a = self.c.audit;
        a.last_write.set(a.event());
        if self.faults.own {
            if self.faults.uncertain_new {
                self.own[k.index()] = Some(v); a.durable_own.set(self.own);
            }
            return Err(Error::Storage);
        }
        self.own[k.index()] = Some(v);
        Ok(())
    }
}
trait Sink {}
struct NoSink;
impl Sink for NoSink {}
enum Target { All }
struct Engine<'a> { store: Store<'a>, me: usize, key: (), active: bool }
impl Engine<'_> {
    fn c(&self) -> &Config { self.store.config().expect("sealed CONFIG") }
    fn d(&self) -> &Descriptor { self.store.descriptor().expect("initialized DESC") }
    fn check(&self) -> Result<()> {
        if !self.active {
            Err(Error::Inactive)
        } else if self.store.descriptor().is_none() {
            Err(Error::Stale)
        } else {
            Ok(())
        }
    }
    pub fn checkpoint(&mut self) -> Result<()> {
        if !self.active {
            return Err(Error::Inactive);
        }
        let r = self.store.flush().map_err(|_| Error::Storage);
        self.finish(r)
    }
    pub fn publication_checkpoint(&mut self) -> Result<()> {
        if !self.active {
            return Err(Error::Inactive);
        }
        let r = self.store.flush_publication().map_err(|_| Error::Storage);
        self.finish(r)
    }
    fn commit(&mut self, d: Descriptor) -> Result<()> {
        self.store.write_descriptor(&d)
    }
    fn finish<T>(&mut self, r: Result<T>) -> Result<T> {
        if matches!(r, Err(Error::Storage | Error::Corrupt | Error::Exhausted)) {
            self.active = false;
        }
        r
    }
    fn current(&self, v: &Vote) -> bool {
        let d = self.d();
        v.content.height == d.height && v.content.round == d.round
    }
    fn own_current(&self, k: VoteKind) -> Option<&Vote> {
        self.store.own(k).filter(|v| self.current(v))
    }
    fn materialize(&mut self, k: VoteKind) -> Result<()> {
        if self.me == usize::MAX {
            // Observers also retain entry/lock transitions without signer output.
            return self.publication_checkpoint();
        }
        let Some(intent) = self.d().intents[k.index()] else {
            return Ok(());
        };
        if intent.height != self.d().height
            || intent.round != self.d().round
            || intent.kind != k
            || intent.signer as usize != self.me
            || (k == VoteKind::Enter && intent.id.is_some())
        {
            return Err(Error::Corrupt);
        }
        let v = match self.own_current(k) {
            Some(v) if v.content == intent => *v,
            Some(_) => return Err(Error::Corrupt),
            None => {
                // The complete intent/lock/evidence image must precede signing,
                // not merely precede emission of the resulting OWN record.
                self.checkpoint()?;
                let v = Vote::try_sign(self.c(), &self.key, intent)?;
                self.store.write_own(k, v)?;
                v
            }
        };
        self.insert_own(v);
        Ok(())
    }
    fn vote(&mut self, k: VoteKind, id: Option<Id>, sink: &mut impl Sink) -> Result<()> {
        if self.d().step == Step::PreRound || self.d().step == Step::Decided {
            return Err(Error::Corrupt);
        }
        if self.me == usize::MAX {
            let mut d = self.d().clone();
            match k {
                VoteKind::Prevote => d.step = Step::Prevote,
                VoteKind::Precommit => d.step = Step::Precommit,
                _ => {}
            }
            self.commit(d)?;
            return Ok(());
        }
        if let Some(old) = self.d().intents[k.index()] {
            if old.id != id {
                return Err(Error::Corrupt);
            }
            return Ok(());
        }
        let mut d = self.d().clone();
        d.intents[k.index()] = Some(VoteContent {
            height: d.height,
            round: d.round,
            kind: k,
            id,
            signer: self.me as u32,
        });
        self.commit(d)?;
        self.materialize(k)?;
        let mut d = self.d().clone();
        match k {
            VoteKind::Prevote => d.step = Step::Prevote,
            VoteKind::Precommit => d.step = Step::Precommit,
            _ => {}
        }
        self.commit(d)?;
        self.emit_vote(k, Target::All, sink)?;
        Ok(())
    }
    fn insert_own(&mut self, _v: Vote) {
        let a = self.c().audit; a.inserts.set(a.inserts.get() + 1);
    }
    fn emit_vote(&mut self, _k: VoteKind, _t: Target, _sink: &mut impl Sink) -> Result<()> {
        self.publication_checkpoint()?;
        let a = self.c().audit; a.publications.set(a.publications.get() + 1);
        Ok(())
    }
    // Explicit boundary adapter, NOT an extracted whole public engine operation.
    // Extracted check and finish surround the private slice as public callers must.
    fn guarded_materialize(&mut self, k: VoteKind) -> Result<()> {
        self.check()?;
        let r = self.materialize(k);
        self.finish(r)
    }
    fn guarded_vote(&mut self, k: VoteKind, id: Option<Id>) -> Result<()> {
        self.check()?;
        let r = self.vote(k, id, &mut NoSink);
        self.finish(r)
    }
}
fn kind() -> VoteKind {
    match kani::any::<u8>() { 0 => VoteKind::Enter, 1 => VoteKind::Prevote, _ => VoteKind::Precommit }
}
fn step() -> Step {
    match kani::any::<u8>() { 0 => Step::PreRound, 1 => Step::Propose, 2 => Step::Prevote,
        3 => Step::Precommit, _ => Step::Decided }
}
fn content() -> VoteContent {
    VoteContent { height: kani::any(), round: kani::any(), kind: kind(),
        id: kani::any(), signer: kani::any() }
}
fn descriptor(k: VoteKind) -> Descriptor {
    let mut d = Descriptor { height: kani::any(), round: kani::any(), step: step(),
        intents: [None; 3], lock: kani::any(), evidence: kani::any() };
    if kani::any() { d.intents[k.index()] = Some(content()); }
    d
}
fn faults() -> Faults {
    let at: u8 = kani::any(); kani::assume(at <= 2);
    Faults { descriptor_at: at, full: kani::any(), publication: kani::any(),
        own: kani::any(), sign: kani::any(), uncertain_new: kani::any() }
}
fn engine<'a>(a: &'a Audit, d: Descriptor, f: Faults, own: Option<Vote>, k: VoteKind) -> Engine<'a> {
    let mut votes = [None; 3]; votes[k.index()] = own;
    a.durable_own.set(votes); // supplied OWN records have a preexisting provenance premise
    Engine { store: Store { d, own: votes, c: Config { audit: a }, faults: f,
        descriptor_writes: 0 }, me: a.me, key: (), active: true }
}
fn me() -> usize { if kani::any() { usize::MAX } else { kani::any::<u32>() as usize } }
fn valid_intent(d: Descriptor, k: VoteKind, me: usize) -> bool {
    d.intents[k.index()].is_some_and(|i| i.height == d.height && i.round == d.round
        && i.kind == k && i.signer as usize == me && (k != VoteKind::Enter || i.id.is_none()))
}

#[kani::proof]
#[kani::unwind(33)]
fn materialize_arbitrary_intent_own_and_failures() {
    let k = kind(); let d = descriptor(k); let me = me(); let f = faults();
    let own = if kani::any() { Some(Vote { content: content() }) } else { None };
    let a = Audit::new(d, me, f.sign);
    let mut e = engine(&a, d, f, own, k);
    let r = e.guarded_materialize(k);
    assert!(e.store.d == d, "materialize does not replace semantic intent or lock");
    if me == usize::MAX { assert!(a.tries.get() == 0, "observer never invokes signer"); }
    if me != usize::MAX && d.intents[k.index()].is_some() && !valid_intent(d, k, me) {
        assert!(r == Err(Error::Corrupt) && !e.active && a.tries.get() == 0);
    }
    if let Some(v) = own {
        if v.content.height == d.height && v.content.round == d.round {
            assert!(a.tries.get() == 0, "current OWN is replay or rejection, never resigning");
            if me != usize::MAX && valid_intent(d, k, me)
                && d.intents[k.index()] != Some(v.content) {
                assert!(r == Err(Error::Corrupt), "mismatching current OWN rejected");
            }
        }
    }
    assert!(a.signatures.get() <= a.tries.get() && a.tries.get() <= 1);
    if a.tries.get() == 1 { assert!(a.signed.get() == d.intents[k.index()]); }
    if f.full && a.tries.get() == 0 && me != usize::MAX
        && valid_intent(d, k, me) && e.own_current(k).is_none() {
        assert!(r == Err(Error::Storage) && !e.active);
    }
}

#[kani::proof]
#[kani::unwind(33)]
fn vote_immutable_existing_intent_and_nil_lock() {
    let k = kind(); let d = descriptor(k); let me = me(); let f = faults();
    let id: Option<Id> = kani::any();
    let a = Audit::new(d, me, f.sign);
    let mut e = engine(&a, d, f, None, k);
    let r = e.guarded_vote(k, id);
    assert!(e.store.d.lock == d.lock, "vote including nil PC cannot acquire or change a lock");
    assert!(e.store.d.height == d.height && e.store.d.round == d.round);
    if me != usize::MAX && d.step != Step::PreRound && d.step != Step::Decided {
        if let Some(old) = d.intents[k.index()] {
            assert!(e.store.d == d && a.tries.get() == 0, "existing intent cannot be replaced");
            assert!(r == if old.id == id { Ok(()) } else { Err(Error::Corrupt) });
        }
    }
    if me == usize::MAX { assert!(a.tries.get() == 0); }
    if a.tries.get() != 0 {
        let i = a.signed.get().unwrap();
        assert!(i.id == id && i.height == d.height && i.round == d.round && i.kind == k);
    }
    assert!(a.signatures.get() <= a.tries.get() && a.tries.get() <= 1);
    if r.is_ok() && d.intents[k.index()].is_none() && me != usize::MAX {
        assert!(a.tries.get() == 1 && a.signatures.get() == 1);
    }
}

#[kani::proof]
#[kani::unwind(33)]
fn failure_retires_and_blocks_continuation() {
    let k = kind(); let mut d = descriptor(k); let me = kani::any::<u32>() as usize;
    d.step = Step::Propose; d.intents = [None; 3];
    let id: Option<Id> = if k == VoteKind::Enter { None } else { kani::any() };
    let f = faults(); let a = Audit::new(d, me, f.sign);
    let mut e = engine(&a, d, f, None, k);
    let r = e.guarded_vote(k, id);
    if matches!(r, Err(Error::Storage | Error::Corrupt | Error::Exhausted)) {
        assert!(!e.active, "terminal error deactivates, without assuming error outcome");
        let tries = a.tries.get(); let sigs = a.signatures.get(); let durable = a.durable.get();
        let next = e.guarded_materialize(k);
        assert!(next == Err(Error::Inactive));
        assert!(a.tries.get() == tries && a.signatures.get() == sigs);
        assert!(a.durable.get() == durable);
    }
    // Invalid signing is not terminal, but did not produce an actual signature.
    if r == Err(Error::Invalid) { assert!(a.tries.get() == 1 && a.signatures.get() == 0); }
}

#[kani::proof]
#[kani::unwind(33)]
fn checkpoint_and_finish_error_classification() {
    let k = kind(); let d = descriptor(k); let f = faults();
    let a = Audit::new(d, 0, f.sign); let mut e = engine(&a, d, f, None, k);
    let was_active: bool = kani::any(); e.active = was_active;
    let publication: bool = kani::any();
    let r = if publication { e.publication_checkpoint() } else { e.checkpoint() };
    let failed = if publication { f.publication } else { f.full };
    assert!(r == if !was_active { Err(Error::Inactive) } else if failed { Err(Error::Storage) } else { Ok(()) });
    assert!(e.active == (was_active && !failed));
    assert!(a.tries.get() == 0);
    let n: u8 = kani::any(); kani::assume(n < 8);
    let result = match n { 0 => Ok(()), 1 => Err(Error::Config), 2 => Err(Error::Inactive),
        3 => Err(Error::Storage), 4 => Err(Error::Corrupt), 5 => Err(Error::Invalid),
        6 => Err(Error::Stale), _ => Err(Error::Exhausted) };
    let before = e.active;
    assert!(e.finish(result) == result);
    assert!(e.active == (before && !matches!(result, Err(Error::Storage | Error::Corrupt | Error::Exhausted))));
}

#[kani::proof]
#[kani::unwind(33)]
fn reachable_new_signature_and_preexisting_replay() {
    let k = kind(); let mut d = descriptor(k); d.intents = [None; 3]; d.step = Step::Propose;
    let id = if k == VoteKind::Enter { None } else { kani::any() };
    let f = Faults { descriptor_at: 0, full: false, publication: false, own: false,
        sign: false, uncertain_new: kani::any() };
    let a = Audit::new(d, 0, false); let mut e = engine(&a, d, f, None, k);
    assert!(e.guarded_vote(k, id).is_ok());
    assert!(a.tries.get() == 1 && a.signatures.get() == 1 && a.publications.get() == 1);
    assert!(e.guarded_materialize(k).is_ok());
    assert!(a.tries.get() == 1 && a.signatures.get() == 1 && a.inserts.get() == 2);
}

#[kani::proof]
#[kani::unwind(33)]
fn reachable_failures_old_or_new_durable_image() {
    let k = VoteKind::Precommit; let mut d = descriptor(k);
    d.intents = [None; 3]; d.step = Step::Propose;
    let which: u8 = kani::any(); kani::assume(which < 6);
    let f = Faults { descriptor_at: if which == 0 { 1 } else if which == 4 { 2 } else { 0 },
        full: which == 1, sign: which == 2, own: which == 3,
        publication: which == 5, uncertain_new: kani::any() };
    let a = Audit::new(d, 0, f.sign); let mut e = engine(&a, d, f, None, k);
    let r = e.guarded_vote(k, None);
    assert!(r == if which == 2 { Err(Error::Invalid) } else { Err(Error::Storage) });
    assert!(a.tries.get() == if which < 2 { 0 } else { 1 });
    assert!(a.signatures.get() == if which < 3 { 0 } else { 1 });
    assert!(e.active == (which == 2));
    assert!(e.store.d.lock == d.lock);
    if which == 0 || which == 1 {
        let expected = if f.uncertain_new {
            let mut new = d;
            new.intents[k.index()] = Some(VoteContent { height: d.height, round: d.round,
                kind: k, id: None, signer: 0 }); new
        } else { d };
        assert!(a.durable.get() == expected, "both uncertain durability outcomes exercised");
    }
}
