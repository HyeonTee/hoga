//! The loop that keeps a realtime connection alive (`docs/spec/transport-realtime.md`).
//!
//! A broker crate implements [`Session`], which knows the broker's protocol and keeps the
//! subscriptions, and spawns [`run`]. The loop owns the order of events: commands from the
//! handles, frames from the socket, the session's own timer, the loss of the connection and
//! the reconnection. Everything the loop shares with the session goes through `&mut`, so no
//! lock is involved.

use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::time::Duration;

use futures_core::Stream;
use hoga_core::{Error, ErrorKind, RetryPolicy};
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::http::duration_millis;

#[cfg(test)]
mod tests;

/// The waits of the loop.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// With no frame for this long, the connection counts as lost (TRANSPORT-RT-4).
    pub idle: Duration,
    /// The wait after the first failed reconnect attempt; it doubles up to `backoff_max`
    /// (TRANSPORT-RT-7).
    pub backoff: Duration,
    /// The longest wait between reconnect attempts, before the random addition.
    pub backoff_max: Duration,
}

/// Why a session cannot go on with its connection.
#[derive(Debug)]
pub enum Break {
    /// The connection is lost, or an attempt to connect failed. The loop reconnects.
    Lost,
    /// The connection must not be used or opened again. The loop ends with this error
    /// (TRANSPORT-RT-10).
    Fatal(Error),
}

/// A broker's side of a realtime connection: its protocol and its subscriptions.
///
/// The futures must be `Send` because the loop runs in a spawned task.
pub trait Session: Send {
    /// The connection: a stream of frames. Sending is the session's business, so the loop
    /// asks for nothing more.
    type Socket: Stream<Item = Self::Frame> + Unpin + Send;
    /// What the socket yields.
    type Frame: Send;
    /// What a handle asks the session to do.
    type Command: Send;

    /// Opens a connection and restores the session on it: logs in if the broker has a login,
    /// and subscribes again what is alive. [`Break::Lost`] means this attempt failed and
    /// another should be made (TRANSPORT-RT-7).
    fn connect(&mut self) -> impl Future<Output = Result<Self::Socket, Break>> + Send;

    /// Handles a command while there is a connection (TRANSPORT-RT-2).
    fn command(
        &mut self,
        socket: &mut Self::Socket,
        command: Self::Command,
    ) -> impl Future<Output = Result<(), Break>> + Send;

    /// Handles an item of the socket. `None` is the end of its stream (TRANSPORT-RT-3).
    fn frame(
        &mut self,
        socket: &mut Self::Socket,
        frame: Option<Self::Frame>,
    ) -> impl Future<Output = Result<(), Break>> + Send;

    /// When the session wants [`wake`](Self::wake) called, if it does (TRANSPORT-RT-5).
    fn wake_at(&self) -> Option<Instant> {
        None
    }

    /// Called once the time of [`wake_at`](Self::wake_at) has passed.
    fn wake(
        &mut self,
        socket: &mut Self::Socket,
    ) -> impl Future<Output = Result<(), Break>> + Send {
        let _ = socket;
        std::future::ready(Ok(()))
    }

    /// Called once when the connection is lost, before the first attempt to connect again
    /// (TRANSPORT-RT-6).
    fn lost(&mut self) {}

    /// Handles a command that cannot be carried out, because the connection is down or has
    /// ended for good. What waits for an answer is answered with `reason`; what only lets go
    /// of something is carried out (TRANSPORT-RT-8, TRANSPORT-RT-10).
    fn refuse(&mut self, command: Self::Command, reason: &Error);

    /// Ends every subscription: with `fatal` if the connection ended for good, otherwise
    /// because every handle is gone (TRANSPORT-RT-9, TRANSPORT-RT-10).
    fn end(&mut self, fatal: Option<&Error>);

    /// How much is subscribed, for the logs.
    fn subscribed(&self) -> usize;
}

/// Why serving a connection stopped.
enum Stop {
    Lost,
    Finished,
    Fatal(Error),
}

impl From<Break> for Stop {
    fn from(broken: Break) -> Self {
        match broken {
            Break::Lost => Self::Lost,
            Break::Fatal(error) => Self::Fatal(error),
        }
    }
}

/// Why the loop ends.
enum End {
    /// Every handle has been dropped.
    Finished,
    Fatal(Error),
}

/// Runs the session until every sender of `commands` is dropped or the connection ends for
/// good, starting with `socket` (TRANSPORT-RT-1).
pub async fn run<S: Session>(
    mut session: S,
    socket: S::Socket,
    mut commands: mpsc::UnboundedReceiver<S::Command>,
    timing: Timing,
) {
    let mut socket = Some(socket);
    loop {
        let mut current = match socket.take() {
            Some(socket) => socket,
            None => match reconnect(&mut session, &mut commands, timing).await {
                Ok(socket) => socket,
                Err(end) => return finish(session, commands, end),
            },
        };
        match serve(&mut session, &mut current, &mut commands, timing).await {
            Stop::Lost => {
                tracing::warn!(
                    subscribed = session.subscribed(),
                    "the realtime connection was lost; reconnecting"
                );
            }
            Stop::Finished => return finish(session, commands, End::Finished),
            Stop::Fatal(error) => return finish(session, commands, End::Fatal(error)),
        }
    }
}

/// Ends the session and answers what is still waiting (TRANSPORT-RT-9, TRANSPORT-RT-10).
fn finish<S: Session>(mut session: S, mut commands: mpsc::UnboundedReceiver<S::Command>, end: End) {
    commands.close();
    match end {
        End::Finished => session.end(None),
        End::Fatal(error) => {
            tracing::error!(kind = ?error.kind(), "the realtime connection ended");
            session.end(Some(&error));
            while let Ok(command) = commands.try_recv() {
                session.refuse(command, &error);
            }
        }
    }
}

/// The next item of the socket.
async fn next<S: Stream + Unpin>(socket: &mut S) -> Option<S::Item> {
    poll_fn(|context| Pin::new(&mut *socket).poll_next(context)).await
}

/// Serves one connection until it is lost.
async fn serve<S: Session>(
    session: &mut S,
    socket: &mut S::Socket,
    commands: &mut mpsc::UnboundedReceiver<S::Command>,
    timing: Timing,
) -> Stop {
    loop {
        let wake = session.wake_at();
        let handled = tokio::select! {
            biased;
            command = commands.recv() => match command {
                None => return Stop::Finished,
                Some(command) => session.command(socket, command).await,
            },
            () = tokio::time::sleep_until(wake.unwrap_or_else(Instant::now)), if wake.is_some() => {
                session.wake(socket).await
            }
            frame = tokio::time::timeout(timing.idle, next(socket)) => match frame {
                Ok(frame) => session.frame(socket, frame).await,
                Err(_) => {
                    tracing::warn!(
                        idle_ms = duration_millis(timing.idle),
                        "nothing arrived on the realtime connection"
                    );
                    Err(Break::Lost)
                }
            },
        };
        if let Err(broken) = handled {
            return broken.into();
        }
    }
}

/// Connects again, for as long as it takes (TRANSPORT-RT-6, TRANSPORT-RT-7).
async fn reconnect<S: Session>(
    session: &mut S,
    commands: &mut mpsc::UnboundedReceiver<S::Command>,
    timing: Timing,
) -> Result<S::Socket, End> {
    session.lost();
    let backoff = RetryPolicy::default()
        .with_base_delay(timing.backoff)
        .with_max_delay(timing.backoff_max);
    let mut failures = 0_u32;
    loop {
        if failures > 0 {
            let delay = backoff.delay(failures);
            tracing::warn!(
                failures,
                delay_ms = duration_millis(delay),
                "could not restore the realtime connection; trying again"
            );
            idle(session, commands, delay).await?;
        }
        failures = failures.saturating_add(1);
        match session.connect().await {
            Ok(socket) => {
                tracing::info!(
                    subscribed = session.subscribed(),
                    "the realtime connection is restored"
                );
                return Ok(socket);
            }
            Err(Break::Lost) => {}
            Err(Break::Fatal(error)) => return Err(End::Fatal(error)),
        }
    }
}

/// Waits between reconnect attempts while still answering the handles (TRANSPORT-RT-8).
async fn idle<S: Session>(
    session: &mut S,
    commands: &mut mpsc::UnboundedReceiver<S::Command>,
    delay: Duration,
) -> Result<(), End> {
    let wake = tokio::time::sleep(delay);
    tokio::pin!(wake);
    loop {
        tokio::select! {
            biased;
            command = commands.recv() => match command {
                None => return Err(End::Finished),
                // A command is not queued behind a connection that may stay down.
                Some(command) => session.refuse(command, &down()),
            },
            () = &mut wake => return Ok(()),
        }
    }
}

fn down() -> Error {
    Error::new(
        ErrorKind::Transport,
        "the realtime connection is down; hoga is reconnecting",
    )
}
