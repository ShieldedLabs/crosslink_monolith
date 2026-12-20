//! Diagnostic: total time inside each named `tracing` span of the leanVM
//! prover, enabled with `CROSSLINK_SPANS=1`. Nested spans count toward
//! their own name only. Busy time is summed over all threads.
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

struct Open {
    name: &'static str,
    started: Option<Instant>,
    busy: Duration,
}

#[derive(Default)]
pub struct Spans {
    next: std::sync::atomic::AtomicU64,
    open: Mutex<HashMap<u64, Open>>,
    totals: Mutex<HashMap<&'static str, (Duration, usize)>>,
}

impl Spans {
    pub fn install() {
        if std::env::var_os("CROSSLINK_SPANS").is_none() {
            return;
        }
        let _ = tracing::subscriber::set_global_default(Spans::default());
    }

    pub fn report(label: &str) {
        tracing::dispatcher::get_default(|d| {
            if let Some(s) = d.downcast_ref::<Spans>() {
                let mut rows: Vec<_> = s
                    .totals
                    .lock()
                    .unwrap()
                    .drain()
                    .map(|(k, (d, n))| (k, d, n))
                    .collect();
                rows.sort_by(|a, b| b.1.cmp(&a.1));
                eprintln!("spans after {label}:");
                for (name, d, n) in rows {
                    eprintln!("  span={name:<22} busy_s={:.4} count={n}", d.as_secs_f64());
                }
            }
        });
    }
}

impl Subscriber for Spans {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, span: &Attributes<'_>) -> Id {
        let id = 1 + self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.open.lock().unwrap().insert(
            id,
            Open {
                name: span.metadata().name(),
                started: None,
                busy: Duration::ZERO,
            },
        );
        Id::from_u64(id)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, _: &Event<'_>) {}
    fn enter(&self, id: &Id) {
        if let Some(o) = self.open.lock().unwrap().get_mut(&id.into_u64()) {
            o.started = Some(Instant::now());
        }
    }
    fn exit(&self, id: &Id) {
        if let Some(o) = self.open.lock().unwrap().get_mut(&id.into_u64())
            && let Some(t) = o.started.take()
        {
            o.busy += t.elapsed();
        }
    }
    fn try_close(&self, id: Id) -> bool {
        if let Some(o) = self.open.lock().unwrap().remove(&id.into_u64()) {
            let mut totals = self.totals.lock().unwrap();
            let e = totals.entry(o.name).or_insert((Duration::ZERO, 0));
            e.0 += o.busy;
            e.1 += 1;
        }
        true
    }
}
