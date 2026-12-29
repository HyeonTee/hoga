# The loop that keeps a realtime connection alive

- Status: Implemented
- Related ADRs: ADR-0003, ADR-0011, ADR-0016

## Scope

Covers the loop `hoga-transport` runs for a broker crate's realtime connection: serving a connection, noticing its loss, reconnecting with a growing wait, answering the handles while there is no connection, and ending.

Does not cover:

- Opening a socket, logging in, the messages of a subscription, how frames are read, and which answers end the connection for good. Each broker's realtime spec covers them ([kis-realtime](kis-realtime.md), [kiwoom-realtime](kiwoom-realtime.md)), and states the behaviour a user sees, including the reconnection (KIS-RT-40 to 47, KIWOOM-RT-40 to 47). This spec is what those requirements are built on.
- The subscription a user holds and its buffer. [core-realtime](core-realtime.md) covers them.
- The wait between attempts. [core-retry](core-retry.md) covers it.

## Public API

`hoga-transport` is not for use by programs and makes no promise of stability (ADR-0016). This is what the broker crates build on.

```rust
pub trait Session: Send {
    type Socket: Stream<Item = Self::Frame> + Unpin + Send;
    type Frame: Send;
    type Command: Send;

    async fn connect(&mut self) -> Result<Self::Socket, Break>;
    async fn command(&mut self, socket: &mut Self::Socket, command: Self::Command) -> Result<(), Break>;
    async fn frame(&mut self, socket: &mut Self::Socket, frame: Option<Self::Frame>) -> Result<(), Break>;
    fn wake_at(&self) -> Option<Instant>;
    async fn wake(&mut self, socket: &mut Self::Socket) -> Result<(), Break>;
    fn lost(&mut self);
    fn refuse(&mut self, command: Self::Command, reason: &Error);
    fn end(&mut self, fatal: Option<&Error>);
    fn subscribed(&self) -> usize;
}

pub enum Break { Lost, Fatal(Error) }
pub struct Timing { pub idle: Duration, pub backoff: Duration, pub backoff_max: Duration }

pub async fn run<S: Session>(session: S, socket: S::Socket, commands: UnboundedReceiver<S::Command>, timing: Timing);
```

The session is the broker's part: it knows the protocol and keeps the subscriptions. The loop owns the order of events and the reconnection.

## Requirements

### Serving a connection

- **TRANSPORT-RT-1**: `run` serves the socket it is given first. `connect` is not called while that socket lasts.
- **TRANSPORT-RT-2**: Each command received is handed to `command` with the socket, in the order sent. A waiting command is handled before a waiting frame.
- **TRANSPORT-RT-3**: Each item of the socket is handed to `frame`. The end of the socket's stream is handed over as `None`, and the session says whether that is a loss.
- **TRANSPORT-RT-4**: If no item arrives for `Timing::idle`, the connection is lost. A frame of any kind restarts the wait.
- **TRANSPORT-RT-5**: While `wake_at` returns a time, `wake` is called with the socket once that time has passed. It is asked again after every event, so the session can move or clear it. A waiting command is handled first; a waiting frame after.

### Reconnecting

- **TRANSPORT-RT-6**: When `command`, `frame` or `wake` returns `Break::Lost`, or TRANSPORT-RT-4 applies, the loop calls `lost` once and then `connect`, at once. The socket is dropped.
- **TRANSPORT-RT-7**: `connect` opens a connection and restores the session on it. When it returns `Break::Lost` the attempt failed: the loop waits and calls it again, without a limit on the number of attempts. The wait is `Timing::backoff` after the first failure, doubling up to `Timing::backoff_max`, with up to 50% added at random (CORE-RETRY-3).
- **TRANSPORT-RT-8**: A command that arrives during that wait is handed to `refuse` at once with a `Transport` error saying the connection is down. It is not kept for the next connection. Commands sent while `connect` is running are handled after it returns: by `command` if it succeeded, by `refuse` if it failed.

### Ending

- **TRANSPORT-RT-9**: When every sender of the command channel has been dropped, the loop calls `end(None)` and returns, whether it is serving a connection or waiting to reconnect.
- **TRANSPORT-RT-10**: When `connect`, `command`, `frame` or `wake` returns `Break::Fatal`, the loop stops for good: it closes the command channel, calls `end` with the error, hands every command still waiting to `refuse` with the same error, and returns. It does not reconnect.
- **TRANSPORT-RT-11**: Dropping the future of `run` stops the loop where it is and drops the session and the socket. Nothing is called on the session.

### Logging

- **TRANSPORT-RT-12**: A loss, each failed attempt with its wait, a restoration and a fatal end are recorded in `tracing`, with the number `subscribed` returns and the kind of the error. Frames, commands and the message of the error are not logged (ADR-0011).

## Tests

The tests use a session that records what it is called with, a socket fed from a channel, and paused time. Each broker crate tests the behaviour a user sees against its own fake server.

Requirements verified by code review: TRANSPORT-RT-11. Nothing can observe that nothing was called.
