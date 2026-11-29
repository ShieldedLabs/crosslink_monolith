// Proof template: all EXTRACT blocks are complete unchanged production bodies.
#![allow(dead_code)]
use std::convert::TryFrom;
type Id = [u8; 32];
type Result<T> = std::result::Result<T, Error>;
#[derive(Clone, Copy, Debug, PartialEq, Eq, kani::Arbitrary)]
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
pub struct Limits {
    pub max_members: usize,
    pub max_body: usize,
}
const SCALAR_BYTES: usize = 4096;
const MEMBER_BYTES: usize = 40;
const OPTIONAL_VOTE_BYTES: usize = 119;
pub fn image_size(limits: Limits) -> Result<usize> {
    if limits.max_members == 0
        || limits.max_members > u32::MAX as usize
        || limits.max_body == 0
        || u64::try_from(limits.max_body).is_err()
    {
        return Err(Error::Config);
    }
    let members = limits
        .max_members
        .checked_mul(2 * MEMBER_BYTES + 4 * OPTIONAL_VOTE_BYTES)
        .ok_or(Error::Config)?;
    let bodies = limits.max_body.checked_mul(3).ok_or(Error::Config)?;
    let size = SCALAR_BYTES
        .checked_add(members)
        .and_then(|n| n.checked_add(bodies))
        .ok_or(Error::Config)?;
    if size > isize::MAX as usize {
        return Err(Error::Config);
    }
    Ok(size)
}
pub fn image_regions(limits: Limits) -> Result<[std::ops::Range<usize>; 4]> {
    let size = image_size(limits)?;
    let metadata = size - 3 * limits.max_body;
    Ok([
        0..metadata,
        metadata..metadata + limits.max_body,
        metadata + limits.max_body..metadata + 2 * limits.max_body,
        metadata + 2 * limits.max_body..size,
    ])
}
#[derive(Clone, Copy, Debug, Default)]
struct BodyCache {
    len: usize,
    digest: Id,
    dirty: bool,
}
impl BodyCache {
    fn needs_update(&self, canonical: bool, len: usize) -> bool {
        !canonical || self.dirty || self.len != len
    }
}
// Reduced interfaces for flush CONTROL only. These are not the actual codec,
// MemoryStore, image bytes, backend, metrics, or physical durability semantics.
struct Body { length: usize }
impl Body { fn len(&self) -> usize { self.length } }
struct Memory {
    bodies: [Body; 3],
    encode_error: Option<Error>,
    encodes: std::cell::Cell<u8>,
}
struct ImageCache { canonical: bool, bodies: [BodyCache; 3] }
struct Timer;
impl Timer { fn start(&self) {} }
struct Metrics { backend_replace: Timer }
struct Backend {
    error: Option<Error>, calls: u8, count: usize,
    regions: [std::ops::Range<usize>; 4],
}
impl Backend {
    fn replace_regions(&mut self, _image: &[u8; 1], regions: &[std::ops::Range<usize>]) -> Result<()> {
        self.calls += 1;
        self.count = regions.len();
        for i in 0..regions.len() { self.regions[i] = regions[i].clone(); }
        // No model of durable old/new bytes: either outcome remains external.
        match self.error { Some(error) => Err(error), None => Ok(()) }
    }
}
fn encode_observed(memory: &Memory, _limits: Limits, _image: &mut [u8; 1],
                   cache: &mut ImageCache, _metrics: Option<&Metrics>) -> Result<()> {
    memory.encodes.set(memory.encodes.get() + 1);
    // Deliberately mutate cache even on error. The proof must derive poison from
    // the source, not assume rollback or immutable cache on a failing encode.
    cache.canonical = true;
    for i in 0..3 {
        cache.bodies[i].dirty = false;
        cache.bodies[i].len = memory.bodies[i].len();
    }
    match memory.encode_error { Some(error) => Err(error), None => Ok(()) }
}
struct DurableStore {
    backend: Backend, limits: Limits, memory: Memory, image: [u8; 1],
    cache: ImageCache, dirty: bool, publication_dirty: bool, poisoned: bool,
    metrics: Option<&'static Metrics>,
}
impl DurableStore {
    fn ready(&self) -> Result<()> {
        if self.poisoned {
            Err(Error::Storage)
        } else {
            Ok(())
        }
    }
    fn mutation_result(&mut self, result: Result<()>) -> Result<()> {
        if result.is_err() {
            self.poisoned = true;
            // Even an applied-then-error replacement, or a non-Storage backend
            // error, must deactivate the core before any further sign/callback.
            Err(Error::Storage)
        } else {
            Ok(())
        }
    }
    fn flush(&mut self) -> Result<()> {
        self.ready()?;
        if self.dirty {
            let result = (|| {
                // Snapshot dirt before encoding updates the cache. Metadata is
                // always rewritten; first use and v1 conversion select all four
                // regions. Keep the list bounded without another allocation.
                let layout = image_regions(self.limits)?;
                let mut changed: [_; 4] = std::array::from_fn(|_| 0..0);
                changed[0] = layout[0].clone();
                let mut count = 1;
                for slot in 0..3 {
                    if self.cache.bodies[slot]
                        .needs_update(self.cache.canonical, self.memory.bodies[slot].len())
                    {
                        changed[count] = layout[slot + 1].clone();
                        count += 1;
                    }
                }
                encode_observed(
                    &self.memory,
                    self.limits,
                    &mut self.image,
                    &mut self.cache,
                    self.metrics.as_deref(),
                )?;
                let _timer = self.metrics.as_ref().map(|m| m.backend_replace.start());
                self.backend.replace_regions(&self.image, &changed[..count])
            })();
            self.mutation_result(result)?;
            self.dirty = false;
            self.publication_dirty = false;
        }
        Ok(())
    }
    fn flush_publication(&mut self) -> Result<()> {
        self.ready()?;
        if self.publication_dirty {
            self.flush()?;
        }
        Ok(())
    }
}
fn empty_store() -> DurableStore {
    DurableStore {
        backend: Backend { error: None, calls: 0, count: 0, regions: std::array::from_fn(|_| 0..0) },
        limits: Limits { max_members: 1, max_body: 1 },
        memory: Memory { bodies: std::array::from_fn(|_| Body { length: 0 }),
                         encode_error: None, encodes: std::cell::Cell::new(0) },
        image: [0], cache: ImageCache { canonical: false, bodies: [BodyCache::default(); 3] },
        dirty: false, publication_dirty: false, poisoned: false, metrics: None,
    }
}

fn any_limits() -> Limits {
    Limits { max_members: kani::any(), max_body: kani::any() }
}
// Constructive, assumption-free admitted domain: every valid pair is represented
// identically by some raw member/body inputs; inadmissible raw values map to 1.
fn any_admissible_limits() -> Limits {
    let raw_members: u32 = kani::any();
    let members = if raw_members == 0 { 1 } else { raw_members as usize };
    let metadata = 4096usize + members * 556usize;
    let largest_body = (isize::MAX as usize - metadata) / 3;
    let raw_body: usize = kani::any();
    let body = if raw_body != 0 && raw_body <= largest_body { raw_body } else { 1 };
    Limits { max_members: members, max_body: body }
}
// Independent mathematical specification. Constants here are intentionally literal
// format values; the subject above uses the actual extracted production constants.
fn expected_size(limits: Limits) -> u128 {
    4096u128 + (limits.max_members as u128) * (2u128 * 40 + 4u128 * 119)
        + 3u128 * (limits.max_body as u128)
}
fn expected_accepts(limits: Limits) -> bool {
    limits.max_members != 0 && limits.max_members as u128 <= u32::MAX as u128
        && limits.max_body != 0 && limits.max_body as u128 <= u64::MAX as u128
        && expected_size(limits) <= isize::MAX as u128
}

#[kani::proof]
fn image_size_exact_all_usize() {
    assert!(usize::BITS == 64, "proof target is production x86_64 usize");
    let limits = any_limits();
    let result = image_size(limits);
    assert!(result.is_ok() == expected_accepts(limits), "exact layout acceptance iff mathematical bounds");
    match result {
        Ok(size) => {
            assert!(size as u128 == expected_size(limits), "exact widened image size");
            assert!(size <= isize::MAX as usize, "allocation-size ceiling");
        }
        Err(error) => assert!(error == Error::Config, "invalid layout fails with Config"),
    }
}

#[kani::proof]
#[kani::unwind(5)]
fn image_regions_exact_all_usize() {
    assert!(usize::BITS == 64, "proof target is production x86_64 usize");
    let limits = any_limits();
    let result = image_regions(limits);
    assert!(result.is_ok() == expected_accepts(limits), "regions reject exactly invalid limits");
    match result {
        Ok(regions) => {
            let size = image_size(limits).unwrap();
            let metadata = 4096u128 + (limits.max_members as u128) * 556u128;
            assert!(regions[0].start == 0, "coverage starts at zero");
            assert!(regions[0].end as u128 == metadata, "exact metadata allowance");
            assert!(regions[3].end == size, "coverage ends at exact image size");
            for i in 0..4 {
                assert!(regions[i].start < regions[i].end, "nonempty ordered region");
                assert!(regions[i].end <= size, "every region inside image");
                if i != 0 {
                    assert!(regions[i - 1].end == regions[i].start, "adjacency implies no gaps or overlap");
                    assert!(regions[i].end - regions[i].start == limits.max_body, "three equal full body regions");
                    assert!(regions[i].start as u128 == metadata + (i as u128 - 1) * limits.max_body as u128,
                        "exact widened body offset");
                }
            }
        }
        Err(error) => assert!(error == Error::Config, "invalid regions fail with Config"),
    }
}

#[kani::proof]
fn reachable_layout_boundaries() {
    assert!(usize::BITS == 64, "proof target is production x86_64 usize");
    // No result assumptions: each assertion must be reached unconditionally.
    let arbitrary_members: u32 = kani::any();
    let members = if arbitrary_members == 0 { 1 } else { arbitrary_members as usize };
    let metadata = 4096usize + members * 556usize;
    let largest_body = (isize::MAX as usize - metadata) / 3;
    let at = Limits { max_members: members, max_body: largest_body };
    let above = Limits { max_members: members, max_body: largest_body + 1 };
    assert!(image_size(at).is_ok(), "every admitted member count has a reachable maximal body");
    assert!(image_regions(at).is_ok(), "maximal body layout reachable");
    assert!(image_size(above) == Err(Error::Config), "next body size rejected at isize ceiling");
    assert!(image_size(Limits { max_members: 1, max_body: 1 }) == Ok(4655), "minimum layout accepted");
    assert!(image_size(Limits { max_members: 0, max_body: 1 }) == Err(Error::Config), "zero members rejected");
    assert!(image_size(Limits { max_members: 1, max_body: 0 }) == Err(Error::Config), "zero body rejected");
    assert!(image_size(Limits { max_members: u32::MAX as usize + 1, max_body: 1 }) == Err(Error::Config),
        "first unrepresentable member count rejected");
    assert!(image_size(Limits { max_members: usize::MAX, max_body: usize::MAX }) == Err(Error::Config),
        "maximum machine inputs rejected without panic");
}

#[kani::proof]
fn body_cache_predicate_all_usize() {
    let old_len: usize = kani::any();
    let new_len: usize = kani::any();
    let canonical: bool = kani::any();
    let dirty: bool = kani::any();
    // Digest is irrelevant to this actual predicate; no digest validity is claimed.
    let cache = BodyCache { len: old_len, digest: [0; 32], dirty };
    let update = cache.needs_update(canonical, new_len);
    assert!(!update == (canonical && !dirty && old_len == new_len), "reuse iff canonical clean same length");
    assert!(!cache.needs_update(true, old_len) == !dirty, "same-length explicit dirt still invalidates");
    assert!(cache.needs_update(false, new_len), "noncanonical always invalidates");
}

#[kani::proof]
fn poison_monotone_and_error_mapping() {
    let initial: bool = kani::any();
    let first: Result<()> = kani::any();
    let second: Result<()> = kani::any();
    let mut store = empty_store();
    store.poisoned = initial;
    assert!(store.ready().is_ok() == !initial, "initial ready matches poison");
    let result = store.mutation_result(first);
    assert!(result == if first.is_err() { Err(Error::Storage) } else { Ok(()) }, "all mutation errors map to Storage");
    assert!(store.poisoned == (initial || first.is_err()), "first error poisons without assuming outcome");
    assert!(store.ready() == if store.poisoned { Err(Error::Storage) } else { Ok(()) }, "poisoned ready fails closed");
    let after_first = store.poisoned;
    let result = store.mutation_result(second);
    assert!(result == if second.is_err() { Err(Error::Storage) } else { Ok(()) }, "second error classification");
    assert!(store.poisoned == (initial || first.is_err() || second.is_err()), "poison monotonic over two arbitrary results");
    assert!(!after_first || store.poisoned, "success never clears poison");
    assert!(store.ready().is_ok() == !store.poisoned, "continuation ready rejects every poisoned state");
}

#[kani::proof]
#[kani::unwind(5)]
fn flush_control_and_snapshot_all_usize() {
    assert!(usize::BITS == 64, "flush proof target is production x86_64 usize");
    let mut store = empty_store();
    store.limits = any_limits();
    store.poisoned = kani::any();
    store.dirty = kani::any();
    store.publication_dirty = kani::any();
    store.memory.encode_error = kani::any();
    store.backend.error = kani::any();
    store.cache.canonical = kani::any();
    if kani::any() { store.metrics = Some(&Metrics { backend_replace: Timer }); }
    let mut selected = [false; 3];
    for i in 0..3 {
        store.memory.bodies[i].length = kani::any();
        store.cache.bodies[i].len = kani::any();
        store.cache.bodies[i].dirty = kani::any();
        selected[i] = !store.cache.canonical || store.cache.bodies[i].dirty
            || store.cache.bodies[i].len != store.memory.bodies[i].len();
    }
    let initial_poison = store.poisoned;
    let initial_dirty = store.dirty;
    let initial_publication = store.publication_dirty;
    let publication_only: bool = kani::any();
    let attempt = !initial_poison && initial_dirty && (!publication_only || initial_publication);
    // Modular oracle: image_regions_exact_all_usize independently proves this
    // unchanged pure source function against the widened mathematical spec.
    // Reusing its result avoids re-solving 128-bit arithmetic inside the much
    // larger control/array-selection formula. This is not a stub or assumption.
    let expected_layout = image_regions(store.limits);
    let valid = expected_layout.is_ok();
    let encode_called = attempt && valid;
    let backend_called = encode_called && store.memory.encode_error.is_none();
    let failed_attempt = attempt && (!valid || store.memory.encode_error.is_some() || store.backend.error.is_some());
    let expected_error = initial_poison || failed_attempt;
    let result = if publication_only { store.flush_publication() } else { store.flush() };
    assert!(result == if expected_error { Err(Error::Storage) } else { Ok(()) }, "flush derives exact error from control and interface outcomes");
    assert!(store.poisoned == expected_error, "flush error poisons regardless of error variant");
    assert!(store.memory.encodes.get() == encode_called as u8, "layout checked before encode; clean and poisoned do no work");
    assert!(store.backend.calls == backend_called as u8, "replacement only after successful encoding");
    let completed = attempt && !failed_attempt;
    assert!(store.dirty == (initial_dirty && !completed), "dirty cleared only on successful replacement");
    assert!(store.publication_dirty == (initial_publication && !completed), "publication dirt cleared only on successful replacement");
    if backend_called {
        let layout = expected_layout.unwrap();
        assert!(store.backend.regions[0].start == layout[0].start && store.backend.regions[0].end == layout[0].end,
            "metadata selected on every replacement");
        let mut count = 1usize;
        for i in 0..3 {
            if selected[i] {
                assert!(store.backend.regions[count].start == layout[i + 1].start
                    && store.backend.regions[count].end == layout[i + 1].end,
                    "body selection uses pre-encode dirt and lengths in physical order");
                count += 1;
            }
        }
        assert!(store.backend.count == count && count <= 4, "exact bounded region count");
    }
    let previous_encodes = store.memory.encodes.get();
    let previous_calls = store.backend.calls;
    // Publication-only may deliberately leave progress dirty without a flush;
    // only test a no-work continuation when poisoned or already clean.
    if expected_error || !store.dirty {
        let continuation = store.flush();
        assert!(continuation == if expected_error { Err(Error::Storage) } else { Ok(()) }, "flush continuation rejects poisoned or accepts clean state");
        assert!(store.memory.encodes.get() == previous_encodes && store.backend.calls == previous_calls,
            "poisoned or already clean continuation performs no encode or replacement");
    }
}

#[kani::proof]
#[kani::unwind(5)]
fn reachable_flush_success_and_each_failure() {
    assert!(usize::BITS == 64, "flush witness target is production x86_64 usize");
    let mut store = empty_store();
    store.limits = any_admissible_limits();
    assert!(expected_accepts(store.limits), "constructed arbitrary deployment is admissible without assumptions");
    store.dirty = true;
    store.publication_dirty = true;
    let stage: u8 = kani::any();
    kani::assume(stage <= 2); // finite interface-failure selector, not an outcome
    let error: Error = kani::any();
    if stage == 1 { store.memory.encode_error = Some(error); }
    if stage == 2 { store.backend.error = Some(error); }
    let result = store.flush_publication();
    assert!(result == if stage == 0 { Ok(()) } else { Err(Error::Storage) }, "reachable success and both independent failure stages");
    assert!(store.poisoned == (stage != 0), "source poisoning derived for every error variant");
    assert!(store.memory.encodes.get() == 1, "each selected scenario reaches encoder");
    assert!(store.backend.calls == if stage == 1 { 0 } else { 1 }, "only encode failure prevents replacement invocation");
    if stage != 1 {
        assert!(store.backend.count == 4, "noncanonical first encoding selects all four regions");
    }
    assert!(store.dirty == (stage != 0) && store.publication_dirty == (stage != 0), "only success clears both dirt flags");
    let calls = store.backend.calls;
    let continuation = store.flush_publication();
    assert!(continuation == result, "success clean no-op or poisoned error persists");
    assert!(store.memory.encodes.get() == 1 && store.backend.calls == calls, "no backend retry after failure or clean success");
}
