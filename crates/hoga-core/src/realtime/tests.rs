//! Tests for subscriptions. `core_rt_N` in a name points at `CORE-RT-N` in `core-realtime.md`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::Poll;

use super::*;
use crate::ErrorKind;

fn pair(capacity: usize, when_full: WhenFull) -> (Publisher<u32>, Subscription<u32>) {
    channel(NonZeroUsize::new(capacity).unwrap(), when_full)
}

async fn next(subscription: &mut Subscription<u32>) -> Update<u32> {
    subscription.next().await.unwrap().unwrap()
}

/// Polls the future once and says whether it is still waiting.
async fn is_waiting(future: impl Future) -> bool {
    let mut future = pin!(future);
    std::future::poll_fn(|context| Poll::Ready(future.as_mut().poll(context).is_pending())).await
}

fn failure() -> Error {
    Error::new(ErrorKind::Other, "the connection has ended")
}

#[tokio::test]
async fn core_rt_30_values_up_to_the_capacity_arrive_in_order() {
    let (publisher, mut subscription) = pair(3, WhenFull::DropOldest);

    for value in 1..=3 {
        publisher.send(value).await;
    }

    for expected in 1..=3 {
        assert_eq!(next(&mut subscription).await, Update::Data(expected));
    }
    // Nothing is buffered now, so the consumer waits.
    assert!(is_waiting(subscription.next()).await);
}

#[tokio::test]
async fn core_rt_31_a_full_buffer_drops_its_oldest_values_and_says_how_many() {
    let (publisher, mut subscription) = pair(2, WhenFull::DropOldest);

    for value in 1..=5 {
        publisher.send(value).await;
    }

    assert_eq!(
        next(&mut subscription).await,
        Update::Gap(Gap::Dropped { count: 3 })
    );
    assert_eq!(next(&mut subscription).await, Update::Data(4));
    assert_eq!(next(&mut subscription).await, Update::Data(5));
    // Having caught up, it loses nothing more.
    publisher.send(6).await;
    assert_eq!(next(&mut subscription).await, Update::Data(6));
}

#[tokio::test]
async fn core_rt_31_the_gap_sits_where_the_dropped_values_were() {
    let (publisher, mut subscription) = pair(2, WhenFull::DropOldest);

    publisher.gap(Gap::Reconnected);
    publisher.send(1).await;
    publisher.send(2).await;
    publisher.send(3).await;

    assert_eq!(next(&mut subscription).await, Update::Gap(Gap::Reconnected));
    assert_eq!(
        next(&mut subscription).await,
        Update::Gap(Gap::Dropped { count: 1 })
    );
    assert_eq!(next(&mut subscription).await, Update::Data(2));
    assert_eq!(next(&mut subscription).await, Update::Data(3));
}

#[tokio::test]
async fn core_rt_32_a_gap_does_not_take_the_place_of_a_value() {
    let (publisher, mut subscription) = pair(2, WhenFull::DropOldest);

    publisher.send(1).await;
    publisher.gap(Gap::Unreadable { count: 1 });
    publisher.gap(Gap::Unreadable { count: 1 });
    publisher.send(2).await;

    // Two values and a gap fit in a buffer of two.
    assert_eq!(next(&mut subscription).await, Update::Data(1));
    assert_eq!(
        next(&mut subscription).await,
        Update::Gap(Gap::Unreadable { count: 2 })
    );
    assert_eq!(next(&mut subscription).await, Update::Data(2));
}

#[tokio::test]
async fn core_rt_32_gaps_of_the_same_kind_are_merged() {
    let (publisher, mut subscription) = pair(2, WhenFull::DropOldest);

    publisher.gap(Gap::Reconnected);
    publisher.gap(Gap::Reconnected);
    publisher.gap(Gap::Dropped { count: 2 });
    publisher.gap(Gap::Dropped { count: 3 });
    publisher.gap(Gap::Unreadable { count: 1 });
    publisher.gap(Gap::Reconnected);

    for expected in [
        Gap::Reconnected,
        Gap::Dropped { count: 5 },
        Gap::Unreadable { count: 1 },
        Gap::Reconnected,
    ] {
        assert_eq!(next(&mut subscription).await, Update::Gap(expected));
    }
}

#[tokio::test]
async fn core_rt_34_waiting_loses_nothing() {
    let (publisher, mut subscription) = pair(1, WhenFull::Wait);
    publisher.send(1).await;

    let send = publisher.send(2);
    let mut send = pin!(send);
    assert!(is_waiting(send.as_mut()).await);

    assert_eq!(next(&mut subscription).await, Update::Data(1));
    send.await;
    assert_eq!(next(&mut subscription).await, Update::Data(2));
}

#[tokio::test]
async fn core_rt_34_a_gap_does_not_wait() {
    let (publisher, mut subscription) = pair(1, WhenFull::Wait);
    publisher.send(1).await;

    publisher.gap(Gap::Reconnected);

    assert_eq!(next(&mut subscription).await, Update::Data(1));
    assert_eq!(next(&mut subscription).await, Update::Gap(Gap::Reconnected));
}

#[tokio::test]
async fn core_rt_36_dropping_the_subscription_releases_a_waiting_send() {
    let (publisher, subscription) = pair(1, WhenFull::Wait);
    publisher.send(1).await;
    let send = publisher.send(2);
    let mut send = pin!(send);
    assert!(is_waiting(send.as_mut()).await);
    assert!(!publisher.is_closed());

    drop(subscription);

    send.await;
    assert!(publisher.is_closed());
    // Whatever is sent now is discarded without waiting.
    publisher.send(3).await;
    publisher.gap(Gap::Reconnected);
}

#[tokio::test]
async fn core_rt_37_a_subscription_is_a_stream() {
    fn assert_stream<S: Stream<Item = Result<Update<u32>>> + Unpin>(_: &S) {}
    let (publisher, mut subscription) = pair(2, WhenFull::DropOldest);
    assert_stream(&subscription);
    publisher.send(1).await;
    publisher.send(2).await;

    let first = std::future::poll_fn(|context| Pin::new(&mut subscription).poll_next(context))
        .await
        .unwrap()
        .unwrap();
    let second = subscription.next().await.unwrap().unwrap();

    assert_eq!((first, second), (Update::Data(1), Update::Data(2)));
}

#[test]
fn core_rt_38_the_items_are_plain_values() {
    fn assert_value<T: Clone + fmt::Debug + Eq + Send + Sync>() {}
    assert_value::<Update<u32>>();
    assert_value::<Gap>();
    assert_value::<WhenFull>();
    let copy = WhenFull::Wait;
    assert_eq!(copy, { copy });
    assert_eq!(WhenFull::default(), WhenFull::DropOldest);

    assert_eq!(
        serde_json::to_string(&Update::Data(7)).unwrap(),
        r#"{"data":7}"#
    );
    assert_eq!(
        serde_json::to_string(&Update::<u32>::Gap(Gap::Dropped { count: 2 })).unwrap(),
        r#"{"gap":{"dropped":{"count":2}}}"#
    );
    assert_eq!(
        serde_json::to_string(&Gap::Reconnected).unwrap(),
        r#""reconnected""#
    );
}

#[tokio::test]
async fn core_rt_39_a_failure_arrives_after_what_is_buffered_and_ends_the_subscription() {
    let (publisher, mut subscription) = pair(2, WhenFull::DropOldest);
    publisher.send(1).await;

    publisher.fail(failure());
    // Nothing is accepted after the end, and a second failure does not replace the first.
    publisher.send(2).await;
    publisher.gap(Gap::Reconnected);
    publisher.fail(Error::new(ErrorKind::Auth, "a later failure"));

    assert_eq!(next(&mut subscription).await, Update::Data(1));
    let error = subscription.next().await.unwrap().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other);
    assert!(subscription.next().await.is_none());
    assert!(subscription.next().await.is_none());
}

#[tokio::test]
async fn core_rt_40_ending_delivers_what_is_buffered_then_none() {
    let (publisher, mut subscription) = pair(2, WhenFull::DropOldest);
    publisher.send(1).await;
    publisher.end();
    publisher.fail(failure());

    assert_eq!(next(&mut subscription).await, Update::Data(1));
    assert!(subscription.next().await.is_none());

    // Dropping the publisher ends the subscription too, and wakes a consumer that is waiting.
    let (publisher, mut subscription) = pair(2, WhenFull::DropOldest);
    let waiting = tokio::spawn(async move { subscription.next().await });
    tokio::task::yield_now().await;
    drop(publisher);
    assert!(waiting.await.unwrap().is_none());
}

#[tokio::test]
async fn core_rt_41_the_hook_runs_once_when_the_subscription_is_dropped() {
    static RUNS: AtomicUsize = AtomicUsize::new(0);
    let (publisher, subscription) = pair(1, WhenFull::Wait);
    let subscription = subscription
        .on_drop(|| panic!("a replaced hook does not run"))
        .on_drop(|| {
            RUNS.fetch_add(1, Ordering::Relaxed);
        });
    publisher.end();
    assert_eq!(RUNS.load(Ordering::Relaxed), 0);

    drop(subscription);

    assert_eq!(RUNS.load(Ordering::Relaxed), 1);
}

#[test]
fn core_rt_42_both_ends_can_cross_threads() {
    fn assert_shared<T: Send + Sync + Unpin>() {}
    assert_shared::<Publisher<u32>>();
    assert_shared::<Subscription<u32>>();
    let (publisher, subscription) = pair(4, WhenFull::Wait);
    assert!(format!("{publisher:?}").contains("Wait"));
    assert!(format!("{subscription:?}").contains('4'));
}

#[tokio::test]
async fn core_rt_43_a_send_dropped_while_waiting_leaves_the_buffer_intact() {
    let (publisher, mut subscription) = pair(1, WhenFull::Wait);
    publisher.send(1).await;
    {
        let send = publisher.send(2);
        let mut send = pin!(send);
        assert!(is_waiting(send.as_mut()).await);
    }

    assert_eq!(next(&mut subscription).await, Update::Data(1));
    publisher.send(3).await;
    assert_eq!(next(&mut subscription).await, Update::Data(3));
}
