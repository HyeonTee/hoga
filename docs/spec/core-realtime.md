# Realtime subscriptions

- Status: Implemented
- Related ADRs: ADR-0002, ADR-0016, ADR-0017
- Related specs: [kis-realtime](kis-realtime.md), [kiwoom-realtime](kiwoom-realtime.md)

## Scope

Covers the two ends of one realtime subscription: `Subscription<T>`, the stream a consumer reads, and `Publisher<T>`, the handle a realtime connection writes to, with the items that travel between them (`Update<T>`, `Gap`) and the setting for a full buffer (`WhenFull`). They do not depend on a broker, so every broker crate returns the same `Subscription<T>`, and a fake broker in a test can make one too.

The connection itself (addresses, logging in, subscribing, keepalive, reconnection) and the types of the values (`Trade`, `OrderBook`, `OrderUpdate`) are covered by each broker's realtime spec.

CORE-RT-31, 32 and 37 are what KIS-RT-31, 32, 37 and KIWOOM-RT-31, 32, 37 were. CORE-RT-30, 34, 36 and 38 are the part of the broker requirements with the same numbers that does not depend on the connection.

## Public API

```rust
// hoga_core::realtime, re-exported by the broker crates except `Publisher` and `channel`

pub fn channel<T>(capacity: NonZeroUsize, when_full: WhenFull) -> (Publisher<T>, Subscription<T>);

#[non_exhaustive]
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum WhenFull { #[default] DropOldest, Wait }

pub struct Publisher<T> { /* private */ }

impl<T> Publisher<T> {
    pub async fn send(&self, value: T);
    pub fn gap(&self, gap: Gap);
    pub fn fail(&self, error: Error);
    pub fn end(&self);
    pub fn is_closed(&self) -> bool;
}

/// `Stream<Item = Result<Update<T>>>`.
pub struct Subscription<T> { /* private */ }

impl<T> Subscription<T> {
    pub async fn next(&mut self) -> Option<Result<Update<T>>>;
    pub fn on_drop(self, hook: impl FnOnce() + Send + Sync + 'static) -> Self;
}

#[non_exhaustive]
pub enum Update<T> {
    Data(T),
    Gap(Gap),
}

#[non_exhaustive]
pub enum Gap {
    Reconnected,
    Dropped { count: u64 },
    Unreadable { count: u64 },
}
```

## Requirements

### Buffer

- **CORE-RT-30**: `channel` returns the two ends of one subscription with a buffer of `capacity` values. `capacity` is a `NonZeroUsize`, so a buffer of 0 cannot be written. Values arrive in the order they were sent, and a consumer with nothing buffered waits.
- **CORE-RT-31**: With `WhenFull::DropOldest` (the default), a value sent while the buffer is full replaces the oldest value in it, and `send` does not wait. The consumer then receives `Gap::Dropped` with the number of values dropped, placed where the dropped values were, before the values that follow them.
- **CORE-RT-32**: A `Gap` item never takes a place away from a value, is never dropped, and `gap` never waits. Consecutive gaps of the same kind are merged into one item: counts are added, and several `Gap::Reconnected` in a row become one.
- **CORE-RT-34**: With `WhenFull::Wait`, `send` waits while the buffer is full until the consumer takes a value, and nothing is dropped.
- **CORE-RT-36**: Dropping the `Subscription` releases a `send` that was waiting. From then on `is_closed` is true, and whatever is sent is discarded without waiting.
- **CORE-RT-43**: Dropping the future of a `send` that is waiting discards its value and leaves the buffer as it was. The next `send` works as usual.

### Reading

- **CORE-RT-37**: `Subscription<T>` implements `Stream` (ADR-0017) and is `Unpin`. `next()` gives the same items without importing a stream extension trait.
- **CORE-RT-38**: `Update<T>` and `Gap` are `Clone`, `Debug`, `PartialEq`, `Eq` and `Serialize`, and are `#[non_exhaustive]`. `WhenFull` is `Clone`, `Copy`, `Debug`, `PartialEq` and `Eq`, and its default is `DropOldest`.
- **CORE-RT-42**: `Publisher<T>` and `Subscription<T>` are `Send` and `Sync` when `T` is `Send`. Their `Debug` output shows the capacity and the setting and none of the values.

### Ending

- **CORE-RT-39**: `fail` ends the subscription with an error: the consumer receives what is already buffered, then the error, then `None`. After the end nothing more is accepted, and a second `fail` does not replace the first error.
- **CORE-RT-40**: `end` ends the subscription without an error: the consumer receives what is already buffered, then `None`. Dropping the `Publisher` does the same, and wakes a consumer that is waiting.
- **CORE-RT-41**: The hook given to `on_drop` runs once, when the `Subscription` is dropped, after a waiting `send` has been released. It runs whether or not the subscription had ended. A second `on_drop` replaces the first hook.

## Edge cases

- **One publisher**: `Publisher<T>` cannot be cloned. A connection that reaches one subscription from several places shares it behind an `Arc`, and the subscription ends when the last holder drops it.
- **A hook that blocks**: The hook runs inside `drop`, so it must not wait. The broker crates send a message to the connection's task on a channel that never waits.
- **A panic while the lock is held**: Every change to the buffer completes in one step, so the buffer stays usable.

## Verification

Each requirement is checked by a test named `core_rt_N_…` in `crates/hoga-core/src/realtime/tests.rs`.
