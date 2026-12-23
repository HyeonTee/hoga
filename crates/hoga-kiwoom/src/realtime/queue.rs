//! The buffer between the connection and one subscription (KIWOOM-RT-30 to 37).
//!
//! The connection's task is the only producer and the `Subscription` the only consumer. The
//! lock is never held across an await.

use std::collections::VecDeque;
use std::pin::pin;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

use hoga_core::Error;
use tokio::sync::Notify;

use super::{Gap, Update, WhenFull};

/// The buffer of one subscription.
pub(crate) struct Queue<T> {
    state: Mutex<State<T>>,
    /// Signalled when the consumer takes an entry or goes away.
    space: Notify,
    capacity: usize,
    mode: WhenFull,
}

struct State<T> {
    items: VecDeque<Update<T>>,
    /// The number of `Update::Data` in `items`. Only these count against the capacity
    /// (KIWOOM-RT-32).
    entries: usize,
    /// The error that ends the subscription, delivered after `items`.
    fatal: Option<Error>,
    /// Nothing more will be produced.
    ended: bool,
    /// The consumer has been dropped.
    abandoned: bool,
    waker: Option<Waker>,
}

impl<T> Queue<T> {
    pub(crate) fn new(capacity: usize, mode: WhenFull) -> Self {
        Self {
            state: Mutex::new(State {
                items: VecDeque::new(),
                entries: 0,
                fatal: None,
                ended: false,
                abandoned: false,
                waker: None,
            }),
            space: Notify::new(),
            capacity,
            mode,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<T>> {
        // Every update completes in one step, so the state is usable even if a thread panicked
        // while holding the lock.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds an entry. Under [`WhenFull::Wait`] it waits for room; otherwise it never waits.
    pub(crate) async fn push(&self, entry: T) {
        let mut entry = Some(entry);
        loop {
            let mut waiting = pin!(self.space.notified());
            // Register before looking, so that a wakeup between the look and the wait is kept.
            waiting.as_mut().enable();
            if self.offer(&mut entry) {
                return;
            }
            waiting.await;
        }
    }

    /// Tries to add the entry without waiting. Returns false if the caller has to wait for
    /// room and try again.
    fn offer(&self, entry: &mut Option<T>) -> bool {
        let mut state = self.lock();
        if state.abandoned || state.ended {
            return true;
        }
        if state.entries >= self.capacity {
            match self.mode {
                WhenFull::DropOldest => state.drop_oldest(),
                WhenFull::Wait => return false,
            }
        }
        if let Some(entry) = entry.take() {
            state.items.push_back(Update::Data(entry));
            state.entries = state.entries.saturating_add(1);
        }
        state.wake();
        true
    }

    /// Adds a gap. It never waits and never displaces an entry (KIWOOM-RT-32).
    pub(crate) fn gap(&self, gap: Gap) {
        let mut state = self.lock();
        if state.abandoned || state.ended {
            return;
        }
        match (state.items.back_mut(), &gap) {
            (Some(Update::Gap(Gap::Dropped { count })), Gap::Dropped { count: more })
            | (Some(Update::Gap(Gap::Unreadable { count })), Gap::Unreadable { count: more }) => {
                *count = count.saturating_add(*more);
            }
            (Some(Update::Gap(Gap::Reconnected)), Gap::Reconnected) => {}
            _ => state.items.push_back(Update::Gap(gap)),
        }
        state.wake();
    }

    /// Ends the subscription with an error, delivered after what is already buffered.
    pub(crate) fn fail(&self, error: Error) {
        let mut state = self.lock();
        if !state.ended {
            state.fatal = Some(error);
            state.ended = true;
        }
        state.wake();
    }

    /// Ends the subscription without an error: the connection is gone for good.
    pub(crate) fn end(&self) {
        let mut state = self.lock();
        state.ended = true;
        state.wake();
    }

    /// The consumer is gone. A producer waiting for room is released (KIWOOM-RT-36).
    pub(crate) fn abandon(&self) {
        {
            let mut state = self.lock();
            state.abandoned = true;
            state.items.clear();
            state.entries = 0;
            state.waker = None;
        }
        self.space.notify_one();
    }

    /// The next item for the consumer.
    pub(crate) fn poll_next(
        &self,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Update<T>, Error>>> {
        let mut state = self.lock();
        if let Some(item) = state.items.pop_front() {
            if matches!(item, Update::Data(_)) {
                state.entries = state.entries.saturating_sub(1);
                drop(state);
                self.space.notify_one();
            }
            return Poll::Ready(Some(Ok(item)));
        }
        if let Some(error) = state.fatal.take() {
            return Poll::Ready(Some(Err(error)));
        }
        if state.ended {
            return Poll::Ready(None);
        }
        state.waker = Some(context.waker().clone());
        Poll::Pending
    }
}

impl<T> State<T> {
    fn wake(&mut self) {
        if let Some(waker) = self.waker.take() {
            waker.wake();
        }
    }

    /// Removes the oldest entry and leaves a `Gap::Dropped` in its place (KIWOOM-RT-31).
    fn drop_oldest(&mut self) {
        let Some(oldest) = self
            .items
            .iter()
            .position(|item| matches!(item, Update::Data(_)))
        else {
            return;
        };
        self.items.remove(oldest);
        self.entries = self.entries.saturating_sub(1);
        let before = oldest
            .checked_sub(1)
            .and_then(|index| self.items.get_mut(index));
        if let Some(Update::Gap(Gap::Dropped { count })) = before {
            *count = count.saturating_add(1);
        } else {
            self.items
                .insert(oldest, Update::Gap(Gap::Dropped { count: 1 }));
        }
    }
}
