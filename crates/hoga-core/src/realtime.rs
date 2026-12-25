//! Realtime subscriptions: the stream a consumer reads and the handle a connection writes to.
//!
//! A broker crate's realtime connection calls [`channel`] once per subscription, keeps the
//! [`Publisher`] and hands the [`Subscription`] to the caller. A crate that implements a broker
//! outside hoga, or a fake broker in a test, does the same.
//!
//! The lock inside is never held across an await.

use std::collections::VecDeque;
use std::fmt;
use std::num::NonZeroUsize;
use std::pin::{Pin, pin};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

use futures_core::Stream;
use tokio::sync::Notify;

use crate::{Error, Result};

#[cfg(test)]
mod tests;

/// What a subscription does with a value that arrives while its buffer is full.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum WhenFull {
    /// Drop the oldest buffered value and tell the consumer with [`Gap::Dropped`]. The
    /// publisher never waits.
    #[default]
    DropOldest,
    /// Wait for the consumer. Nothing is dropped, but [`Publisher::send`] does not return
    /// until there is room. A connection that feeds several subscriptions from one task
    /// stalls all of them, and its keepalive, while it waits.
    Wait,
}

/// One item of a [`Subscription`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Update<T> {
    /// A value.
    Data(T),
    /// Values may be missing between the items before and after this one.
    Gap(Gap),
}

/// Why values may be missing from a [`Subscription`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Gap {
    /// The connection was lost and has been restored. What the broker sent in between is lost;
    /// hoga does not fetch it. A consumer that keeps state should query the current values.
    Reconnected,
    /// The consumer was too slow and the buffer was full, so this many of the oldest values
    /// were dropped ([`WhenFull::DropOldest`]).
    Dropped {
        /// The number of values dropped.
        count: u64,
    },
    /// This many values arrived in a shape hoga could not read.
    Unreadable {
        /// The number of values that could not be read.
        count: u64,
    },
}

/// Creates the two ends of one subscription, with a buffer of `capacity` values.
///
/// Only [`Update::Data`] counts against the capacity; a [`Gap`] never takes the place of a
/// value.
///
/// ```
/// use std::num::NonZeroUsize;
///
/// use hoga_core::realtime::{Gap, Update, WhenFull, channel};
///
/// # tokio::runtime::Builder::new_current_thread().build()?.block_on(async {
/// let capacity = NonZeroUsize::new(2).ok_or("zero")?;
/// let (publisher, mut subscription) = channel(capacity, WhenFull::DropOldest);
///
/// for value in 1..=3 {
///     publisher.send(value).await;
/// }
/// drop(publisher);
///
/// let mut items = Vec::new();
/// while let Some(item) = subscription.next().await {
///     items.push(item?);
/// }
/// assert_eq!(
///     items,
///     [
///         Update::Gap(Gap::Dropped { count: 1 }),
///         Update::Data(2),
///         Update::Data(3),
///     ]
/// );
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// # })?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn channel<T>(capacity: NonZeroUsize, when_full: WhenFull) -> (Publisher<T>, Subscription<T>) {
    let queue = Arc::new(Queue {
        state: Mutex::new(State {
            items: VecDeque::new(),
            values: 0,
            fatal: None,
            ended: false,
            abandoned: false,
            waker: None,
        }),
        space: Notify::new(),
        capacity: capacity.get(),
        when_full,
    });
    let publisher = Publisher {
        queue: Arc::clone(&queue),
    };
    let subscription = Subscription {
        queue,
        on_drop: None,
    };
    (publisher, subscription)
}

/// The writing end of one subscription.
///
/// There is one publisher per subscription and it cannot be cloned. Dropping it ends the
/// subscription, as [`end`](Self::end) does.
pub struct Publisher<T> {
    queue: Arc<Queue<T>>,
}

impl<T> Publisher<T> {
    /// Adds a value.
    ///
    /// Under [`WhenFull::DropOldest`] it returns at once. Under [`WhenFull::Wait`] it waits
    /// while the buffer is full, until the consumer takes a value or the [`Subscription`] is
    /// dropped. A value sent after the subscription has ended or been dropped is discarded.
    ///
    /// Dropping the future while it waits discards the value and leaves the buffer as it was.
    pub async fn send(&self, value: T) {
        let mut value = Some(value);
        loop {
            let mut waiting = pin!(self.queue.space.notified());
            // Register before looking, so that a wakeup between the look and the wait is kept.
            waiting.as_mut().enable();
            if self.queue.offer(&mut value) {
                return;
            }
            waiting.await;
        }
    }

    /// Adds a gap. It never waits and never displaces a value.
    ///
    /// A gap that follows one of the same kind is merged into it: counts are added, and
    /// several [`Gap::Reconnected`] in a row become one.
    pub fn gap(&self, gap: Gap) {
        let mut state = self.queue.lock();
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

    /// Ends the subscription with an error. The consumer receives what is already buffered,
    /// then the error, then `None`. It has no effect on a subscription that has already ended.
    pub fn fail(&self, error: Error) {
        let mut state = self.queue.lock();
        if !state.ended {
            state.fatal = Some(error);
            state.ended = true;
        }
        state.wake();
    }

    /// Ends the subscription without an error. The consumer receives what is already buffered,
    /// then `None`.
    pub fn end(&self) {
        let mut state = self.queue.lock();
        state.ended = true;
        state.wake();
    }

    /// Whether the [`Subscription`] has been dropped.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.queue.lock().abandoned
    }
}

impl<T> Drop for Publisher<T> {
    fn drop(&mut self) {
        self.end();
    }
}

impl<T> fmt::Debug for Publisher<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Publisher")
            .field("capacity", &self.queue.capacity)
            .field("when_full", &self.queue.when_full)
            .finish_non_exhaustive()
    }
}

/// The values of one subscription, as a stream.
///
/// Each item is a value ([`Update::Data`]) or a note that values may be missing
/// ([`Update::Gap`]). An `Err` item means the subscription has ended, and `None` follows it.
/// Dropping the subscription unsubscribes.
///
/// It implements [`Stream`]; [`next`](Self::next) gives the same items without a stream
/// extension trait.
#[must_use = "dropping a subscription unsubscribes"]
pub struct Subscription<T> {
    queue: Arc<Queue<T>>,
    on_drop: Option<Box<dyn FnOnce() + Send + Sync>>,
}

impl<T> Subscription<T> {
    /// Waits for the next item. Returns `None` once the subscription has ended.
    pub async fn next(&mut self) -> Option<Result<Update<T>>> {
        std::future::poll_fn(|context| self.queue.poll_next(context)).await
    }

    /// Sets what runs when the subscription is dropped, after a waiting
    /// [`Publisher::send`] has been released. A connection uses it to unsubscribe.
    ///
    /// It runs once, in `drop`, so it must not block. A second call replaces the first.
    pub fn on_drop(mut self, hook: impl FnOnce() + Send + Sync + 'static) -> Self {
        self.on_drop = Some(Box::new(hook));
        self
    }
}

impl<T> Stream for Subscription<T> {
    type Item = Result<Update<T>>;

    fn poll_next(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.queue.poll_next(context)
    }
}

impl<T> Drop for Subscription<T> {
    fn drop(&mut self) {
        self.queue.abandon();
        if let Some(hook) = self.on_drop.take() {
            hook();
        }
    }
}

impl<T> fmt::Debug for Subscription<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Subscription")
            .field("capacity", &self.queue.capacity)
            .field("when_full", &self.queue.when_full)
            .finish_non_exhaustive()
    }
}

/// The buffer of one subscription.
struct Queue<T> {
    state: Mutex<State<T>>,
    /// Signalled when the consumer takes a value or goes away.
    space: Notify,
    capacity: usize,
    when_full: WhenFull,
}

struct State<T> {
    items: VecDeque<Update<T>>,
    /// The number of `Update::Data` in `items`. Only these count against the capacity.
    values: usize,
    /// The error that ends the subscription, delivered after `items`.
    fatal: Option<Error>,
    /// Nothing more will be produced.
    ended: bool,
    /// The consumer has been dropped.
    abandoned: bool,
    waker: Option<Waker>,
}

impl<T> Queue<T> {
    fn lock(&self) -> MutexGuard<'_, State<T>> {
        // Every update completes in one step, so the state is usable even if a thread panicked
        // while holding the lock.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Tries to add the value without waiting. Returns false if the caller has to wait for
    /// room and try again.
    fn offer(&self, value: &mut Option<T>) -> bool {
        let mut state = self.lock();
        if state.abandoned || state.ended {
            return true;
        }
        if state.values >= self.capacity {
            match self.when_full {
                WhenFull::DropOldest => state.drop_oldest(),
                WhenFull::Wait => return false,
            }
        }
        if let Some(value) = value.take() {
            state.items.push_back(Update::Data(value));
            state.values = state.values.saturating_add(1);
        }
        state.wake();
        true
    }

    /// The consumer is gone. A publisher waiting for room is released.
    fn abandon(&self) {
        {
            let mut state = self.lock();
            state.abandoned = true;
            state.items.clear();
            state.values = 0;
            state.waker = None;
        }
        self.space.notify_one();
    }

    /// The next item for the consumer.
    fn poll_next(&self, context: &mut Context<'_>) -> Poll<Option<Result<Update<T>>>> {
        let mut state = self.lock();
        if let Some(item) = state.items.pop_front() {
            if matches!(item, Update::Data(_)) {
                state.values = state.values.saturating_sub(1);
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

    /// Removes the oldest value and leaves a `Gap::Dropped` in its place.
    fn drop_oldest(&mut self) {
        let Some(oldest) = self
            .items
            .iter()
            .position(|item| matches!(item, Update::Data(_)))
        else {
            return;
        };
        self.items.remove(oldest);
        self.values = self.values.saturating_sub(1);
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
