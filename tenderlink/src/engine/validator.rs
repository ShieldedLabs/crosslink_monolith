//! The validity channel between the tenderlink runtime and the host's validator.
//!
//! Host validation runs on its own thread, never on the engine's event loop.
//! The runtime and that thread share ONE cell: the runtime puts one body in,
//! the validator takes it, checks it and puts one answer back in the same
//! cell. The cell holds a request or an answer or nothing, so a second
//! request has nowhere to go: [`ValidationPort::submit`] refuses while the
//! cell is not empty, and the cell only empties when the runtime takes the
//! answer. Nothing is queued, and no other traffic shares the channel.

use crate::{BlockValue, ClosureToValidateProposedBlock, TMStatus, TMStatusReason};
use std::{
    io,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    task::{Context, Poll, Waker},
};

/// The validator's yes/no, with the reason for a "no". The reason is kept
/// because the host reads it back (a missing PoW block to fetch, logs).
pub type Answer = (TMStatus, TMStatusReason);

enum Cell {
    Empty,
    /// Submitted, not yet taken by the validator.
    Asked(Arc<BlockValue>),
    /// Taken by the validator, not yet answered.
    Checking,
    /// Answered, not yet taken by the runtime.
    Answered(Answer),
}

struct Inner {
    cell: Cell,
    /// The runtime task to wake when the answer lands.
    waker: Option<Waker>,
    /// One side has gone.
    closed: bool,
}

struct Shared {
    inner: Mutex<Inner>,
    asked: Condvar,
}

/// Requests submitted, across every tenderlink runtime in the process, that the
/// validator has not answered yet. A test harness waits for zero.
static OUTSTANDING: AtomicU32 = AtomicU32::new(0);

/// How many submitted validations no validator has answered yet, process-wide.
pub fn outstanding() -> u32 {
    OUTSTANDING.load(Ordering::Acquire)
}

fn answered() {
    OUTSTANDING.fetch_sub(1, Ordering::AcqRel);
}

/// The runtime's end. Not `Clone`: one producer.
pub struct ValidationPort {
    shared: Arc<Shared>,
}

/// The validator's end. Not `Clone`: one consumer.
pub struct Validator {
    shared: Arc<Shared>,
}

/// A fresh, empty channel.
pub fn validation_slot() -> (ValidationPort, Validator) {
    let shared = Arc::new(Shared {
        inner: Mutex::new(Inner {
            cell: Cell::Empty,
            waker: None,
            closed: false,
        }),
        asked: Condvar::new(),
    });
    (
        ValidationPort {
            shared: shared.clone(),
        },
        Validator { shared },
    )
}

/// Why a body was not submitted.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// A request is outstanding or its answer has not been taken.
    Busy,
    /// The validator has gone.
    Closed,
}

impl ValidationPort {
    /// A channel served by a new thread that runs `validate` on each body.
    /// The thread ends once this port is dropped and any check it is running
    /// has finished.
    pub fn spawn(validate: ClosureToValidateProposedBlock) -> io::Result<Self> {
        let (port, mut validator) = validation_slot();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()?;
        std::thread::Builder::new()
            .name("tenderlink-validator".into())
            .spawn(move || {
                while let Some(body) = validator.next() {
                    let answer = runtime.block_on((validate.0)(&body));
                    validator.answer(answer);
                }
            })?;
        Ok(port)
    }

    /// Whether a body can be submitted now.
    pub fn is_free(&self) -> bool {
        let inner = self.shared.inner.lock().unwrap();
        matches!(inner.cell, Cell::Empty) && !inner.closed
    }

    /// Whether an answer is waiting to be taken.
    #[cfg(test)]
    pub(crate) fn is_answered(&self) -> bool {
        matches!(self.shared.inner.lock().unwrap().cell, Cell::Answered(_))
    }

    /// Hand `body` to the validator, if the cell is empty.
    pub fn submit(&mut self, body: Arc<BlockValue>) -> Result<(), Refused> {
        let mut inner = self.shared.inner.lock().unwrap();
        if inner.closed {
            return Err(Refused::Closed);
        }
        if !matches!(inner.cell, Cell::Empty) {
            return Err(Refused::Busy);
        }
        OUTSTANDING.fetch_add(1, Ordering::AcqRel);
        inner.cell = Cell::Asked(body);
        drop(inner);
        self.shared.asked.notify_one();
        Ok(())
    }

    /// The answer to the outstanding request, once it has landed; the cell is
    /// empty again after this returns `Ready`. A validator that has gone with
    /// the request unanswered has answered "no" (unreachable) on its way out.
    pub fn poll_answer(&mut self, cx: &mut Context<'_>) -> Poll<Answer> {
        let mut inner = self.shared.inner.lock().unwrap();
        if let Cell::Answered(answer) = inner.cell {
            inner.cell = Cell::Empty;
            return Poll::Ready(answer);
        }
        inner.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

impl Drop for ValidationPort {
    fn drop(&mut self) {
        let mut inner = self.shared.inner.lock().unwrap();
        inner.closed = true;
        // An unstarted request is withdrawn; a running check finishes and its
        // answer is discarded by `Validator::answer`.
        if matches!(inner.cell, Cell::Asked(_)) {
            inner.cell = Cell::Empty;
            answered();
        }
        drop(inner);
        self.shared.asked.notify_one();
    }
}

impl Validator {
    /// Wait for the next body; `None` once the port has gone.
    pub fn next(&mut self) -> Option<Arc<BlockValue>> {
        let mut inner = self.shared.inner.lock().unwrap();
        loop {
            if inner.closed {
                return None;
            }
            if matches!(inner.cell, Cell::Asked(_)) {
                let Cell::Asked(body) = std::mem::replace(&mut inner.cell, Cell::Checking) else {
                    unreachable!()
                };
                return Some(body);
            }
            inner = self.shared.asked.wait(inner).unwrap();
        }
    }

    /// Answer the body `next` returned.
    pub fn answer(&mut self, answer: Answer) {
        let mut inner = self.shared.inner.lock().unwrap();
        if !matches!(inner.cell, Cell::Checking) {
            debug_assert!(false, "answer without a request being checked");
            return;
        }
        answered();
        if inner.closed {
            inner.cell = Cell::Empty;
            return;
        }
        inner.cell = Cell::Answered(answer);
        let waker = inner.waker.take();
        drop(inner);
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl Drop for Validator {
    fn drop(&mut self) {
        let mut inner = self.shared.inner.lock().unwrap();
        inner.closed = true;
        if matches!(inner.cell, Cell::Asked(_) | Cell::Checking) {
            answered();
            inner.cell = Cell::Answered((TMStatus::Fail, TMStatusReason::ValidatorUnreachable));
        }
        let waker = inner.waker.take();
        drop(inner);
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::task::Waker;

    fn poll(port: &mut ValidationPort) -> Poll<Answer> {
        port.poll_answer(&mut Context::from_waker(Waker::noop()))
    }
    fn body(byte: u8) -> Arc<BlockValue> {
        Arc::new(BlockValue(vec![byte]))
    }

    #[test]
    fn one_request_at_a_time_until_its_answer_is_taken() {
        let (mut port, mut validator) = validation_slot();
        assert!(port.is_free());
        port.submit(body(1)).unwrap();
        assert_eq!(port.submit(body(2)), Err(Refused::Busy), "a second request has no room");
        assert!(poll(&mut port).is_pending());
        assert_eq!(validator.next().unwrap().0, vec![1]);
        assert_eq!(port.submit(body(2)), Err(Refused::Busy), "still busy while checking");
        validator.answer((TMStatus::Fail, TMStatusReason::None));
        assert_eq!(port.submit(body(2)), Err(Refused::Busy), "busy until the answer is taken");
        assert_eq!(poll(&mut port), Poll::Ready((TMStatus::Fail, TMStatusReason::None)));
        assert!(poll(&mut port).is_pending(), "one answer per request");
        port.submit(body(2)).unwrap();
        assert_eq!(validator.next().unwrap().0, vec![2]);
        validator.answer((TMStatus::Pass, TMStatusReason::None));
        assert_eq!(poll(&mut port), Poll::Ready((TMStatus::Pass, TMStatusReason::None)));
    }

    #[test]
    fn a_gone_validator_answers_no_and_refuses_more() {
        let (mut port, mut validator) = validation_slot();
        port.submit(body(1)).unwrap();
        validator.next().unwrap();
        drop(validator);
        assert_eq!(poll(&mut port), Poll::Ready((TMStatus::Fail, TMStatusReason::ValidatorUnreachable)));
        assert_eq!(port.submit(body(2)), Err(Refused::Closed));
    }

    #[test]
    fn the_spawned_validator_runs_off_the_caller_thread_and_ends_with_the_port() {
        let caller = std::thread::current().id();
        let (seen, rx) = std::sync::mpsc::channel();
        let seen = Mutex::new(seen);
        let mut port = ValidationPort::spawn(ClosureToValidateProposedBlock(Arc::new(move |value| {
            seen.lock().unwrap().send(std::thread::current().id()).unwrap();
            let pass = value.0 == [1];
            Box::pin(async move {
                if pass { (TMStatus::Pass, TMStatusReason::None) } else { (TMStatus::Fail, TMStatusReason::None) }
            })
        })))
        .unwrap();
        port.submit(body(1)).unwrap();
        let answer = loop {
            if let Poll::Ready(answer) = poll(&mut port) {
                break answer;
            }
            std::thread::yield_now();
        };
        assert_eq!(answer, (TMStatus::Pass, TMStatusReason::None));
        assert_ne!(rx.recv().unwrap(), caller);
        drop(port);
        assert!(rx.recv().is_err(), "the thread ends, dropping the closure");
    }
}
