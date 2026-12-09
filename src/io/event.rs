//! "Something changed, look again": how tasks on one thread wait for each other.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

/// A broadcast with no payload. A task that cannot go on waits for the next [`Event::notify`] and then checks its
/// condition again.
#[derive(Debug, Default)]
pub struct Event {
    count: Cell<u64>,
    wakers: RefCell<Vec<Waker>>,
}

impl Event {
    /// Wake every task that waits.
    pub fn notify(&self) {
        self.count.set(self.count.get() + 1);
        let wakers = std::mem::take(&mut *self.wakers.borrow_mut());
        for w in wakers {
            w.wake();
        }
    }

    /// Ready after the next `notify` that comes after this call.
    ///
    /// Call it in the same step that found the condition false, with no `.await` in between: then no notify can be
    /// missed.
    pub fn wait(&self) -> Wait<'_> {
        Wait {
            event: self,
            seen: self.count.get(),
        }
    }
}

/// The future of [`Event::wait`].
#[derive(Debug)]
pub struct Wait<'a> {
    event: &'a Event,
    seen: u64,
}

impl Future for Wait<'_> {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.event.count.get() != self.seen {
            return Poll::Ready(());
        }
        self.event.wakers.borrow_mut().push(cx.waker().clone());
        Poll::Pending
    }
}
