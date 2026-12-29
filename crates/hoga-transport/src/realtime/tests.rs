use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use futures_core::Stream;
use hoga_core::{Error, ErrorKind};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::{Break, Session, Timing, run};
use crate::test_log::capture_log;

/// What a test puts on the socket.
#[derive(Debug)]
enum Frame {
    Data(u32),
    Lose,
    Fatal,
}

/// What a test asks through the command channel.
#[derive(Debug)]
enum Command {
    Named(#[expect(dead_code, reason = "read through `Debug`")] &'static str),
    Lose,
    Fatal,
    WakeIn(Duration),
}

/// A socket fed from a channel.
struct Socket(mpsc::UnboundedReceiver<Frame>);

impl Stream for Socket {
    type Item = Frame;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Frame>> {
        self.0.poll_recv(context)
    }
}

fn socket() -> (mpsc::UnboundedSender<Frame>, Socket) {
    let (sender, receiver) = mpsc::unbounded_channel();
    (sender, Socket(receiver))
}

fn fatal() -> Error {
    Error::new(ErrorKind::Configuration, "secret-detail")
}

#[derive(Default)]
struct Shared {
    /// What the loop called, in order.
    calls: Vec<String>,
    /// When each `connect` was called.
    attempts: Vec<Instant>,
    /// What the next calls of `connect` return. With none left, an attempt fails.
    connects: VecDeque<Result<Socket, Break>>,
}

/// A session that records what it is called with.
struct Fake {
    shared: Arc<Mutex<Shared>>,
    wake: Option<Instant>,
    wake_fatal: bool,
}

impl Fake {
    fn note(&self, call: impl Into<String>) {
        self.shared.lock().unwrap().calls.push(call.into());
    }
}

impl Session for Fake {
    type Socket = Socket;
    type Frame = Frame;
    type Command = Command;

    async fn connect(&mut self) -> Result<Socket, Break> {
        let mut shared = self.shared.lock().unwrap();
        shared.calls.push("connect".to_owned());
        shared.attempts.push(Instant::now());
        shared.connects.pop_front().unwrap_or(Err(Break::Lost))
    }

    async fn command(&mut self, _socket: &mut Socket, command: Command) -> Result<(), Break> {
        self.note(format!("command:{command:?}"));
        match command {
            Command::Named(_) => Ok(()),
            Command::Lose => Err(Break::Lost),
            Command::Fatal => Err(Break::Fatal(fatal())),
            Command::WakeIn(delay) => {
                self.wake = Some(Instant::now() + delay);
                Ok(())
            }
        }
    }

    async fn frame(&mut self, _socket: &mut Socket, frame: Option<Frame>) -> Result<(), Break> {
        match frame {
            Some(Frame::Data(number)) => {
                self.note(format!("frame:{number}"));
                Ok(())
            }
            Some(Frame::Lose) => Err(Break::Lost),
            Some(Frame::Fatal) => Err(Break::Fatal(fatal())),
            None => {
                self.note("frame:end");
                Err(Break::Lost)
            }
        }
    }

    fn wake_at(&self) -> Option<Instant> {
        self.wake
    }

    async fn wake(&mut self, _socket: &mut Socket) -> Result<(), Break> {
        self.note("wake");
        self.wake = None;
        if self.wake_fatal {
            return Err(Break::Fatal(fatal()));
        }
        Ok(())
    }

    fn lost(&mut self) {
        self.note("lost");
    }

    fn refuse(&mut self, command: Command, reason: &Error) {
        self.note(format!("refuse:{command:?}:{:?}", reason.kind()));
    }

    fn end(&mut self, fatal: Option<&Error>) {
        self.note(format!("end:{:?}", fatal.map(Error::kind)));
    }

    fn subscribed(&self) -> usize {
        3
    }
}

const TIMING: Timing = Timing {
    idle: Duration::from_secs(30),
    backoff: Duration::from_secs(1),
    backoff_max: Duration::from_secs(4),
};

/// A running loop and the ends a test holds.
struct Running {
    shared: Arc<Mutex<Shared>>,
    frames: mpsc::UnboundedSender<Frame>,
    commands: mpsc::UnboundedSender<Command>,
    task: JoinHandle<()>,
}

impl Running {
    fn start() -> Self {
        Self::start_with(false)
    }

    fn start_with(wake_fatal: bool) -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (frames, first) = socket();
        let (commands, receiver) = mpsc::unbounded_channel();
        let fake = Fake {
            shared: Arc::clone(&shared),
            wake: None,
            wake_fatal,
        };
        let task = tokio::spawn(run(fake, first, receiver, TIMING));
        Self {
            shared,
            frames,
            commands,
            task,
        }
    }

    fn calls(&self) -> Vec<String> {
        self.shared.lock().unwrap().calls.clone()
    }

    /// Makes the next `connect` succeed and returns the sender of its socket.
    fn next_connection(&self) -> mpsc::UnboundedSender<Frame> {
        let (frames, next) = socket();
        self.shared.lock().unwrap().connects.push_back(Ok(next));
        frames
    }
}

/// Lets the loop run without letting any of its waits pass.
async fn settle() {
    tokio::time::sleep(Duration::from_millis(1)).await;
}

#[tokio::test(start_paused = true)]
async fn transport_rt_1_the_given_socket_is_served_without_connecting() {
    let running = Running::start();
    running.frames.send(Frame::Data(1)).unwrap();
    settle().await;
    assert_eq!(running.calls(), ["frame:1"]);
}

#[tokio::test(start_paused = true)]
async fn transport_rt_2_commands_are_handled_in_order_and_before_frames() {
    let running = Running::start();
    running.frames.send(Frame::Data(1)).unwrap();
    running.commands.send(Command::Named("a")).unwrap();
    running.commands.send(Command::Named("b")).unwrap();
    settle().await;
    assert_eq!(
        running.calls(),
        ["command:Named(\"a\")", "command:Named(\"b\")", "frame:1"]
    );
}

#[tokio::test(start_paused = true)]
async fn transport_rt_3_frames_and_the_end_of_the_stream_reach_the_session() {
    let Running {
        shared,
        frames,
        commands,
        task,
    } = Running::start();
    frames.send(Frame::Data(1)).unwrap();
    frames.send(Frame::Data(2)).unwrap();
    settle().await;
    // The other end of the socket goes away.
    drop(frames);
    settle().await;
    let calls = shared.lock().unwrap().calls.clone();
    assert_eq!(
        calls,
        ["frame:1", "frame:2", "frame:end", "lost", "connect"]
    );
    assert!(!task.is_finished());
    drop(commands);
}

#[tokio::test(start_paused = true)]
async fn transport_rt_4_a_silent_connection_is_lost_and_any_frame_restarts_the_wait() {
    let (log, _guard) = capture_log();
    let running = Running::start();
    tokio::time::sleep(Duration::from_secs(20)).await;
    running.frames.send(Frame::Data(1)).unwrap();
    // 45 seconds after the start, 25 after the frame: still served.
    tokio::time::sleep(Duration::from_secs(25)).await;
    assert_eq!(running.calls(), ["frame:1"]);
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(running.calls(), ["frame:1", "lost", "connect"]);
    assert!(
        log.text()
            .contains("nothing arrived on the realtime connection")
    );
}

#[tokio::test(start_paused = true)]
async fn transport_rt_5_the_session_is_woken_at_the_time_it_asked_for() {
    let running = Running::start();
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert!(running.calls().is_empty(), "no wake without a time");

    running
        .commands
        .send(Command::WakeIn(Duration::from_secs(5)))
        .unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(running.calls().len(), 1);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(running.calls().last().map(String::as_str), Some("wake"));

    // The time was cleared, so it is not woken again.
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(running.calls().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn transport_rt_6_a_loss_is_followed_by_an_attempt_at_once() {
    for cause in ["frame", "command"] {
        let running = Running::start();
        let next = running.next_connection();
        let started = Instant::now();
        match cause {
            "frame" => running.frames.send(Frame::Lose).unwrap(),
            _ => running.commands.send(Command::Lose).unwrap(),
        }
        settle().await;
        let attempts = running.shared.lock().unwrap().attempts.clone();
        assert_eq!(attempts.len(), 1, "{cause}");
        assert!(attempts[0] - started < Duration::from_millis(2), "{cause}");
        let calls = running.calls();
        assert_eq!(&calls[calls.len() - 2..], ["lost", "connect"], "{cause}");

        // The new socket is served, the old one is gone.
        assert!(running.frames.send(Frame::Data(9)).is_err(), "{cause}");
        next.send(Frame::Data(7)).unwrap();
        settle().await;
        assert_eq!(running.calls().last().map(String::as_str), Some("frame:7"));
    }
}

#[tokio::test(start_paused = true)]
async fn transport_rt_7_failed_attempts_wait_longer_each_time_without_giving_up() {
    let (log, _guard) = capture_log();
    let running = Running::start();
    running.frames.send(Frame::Lose).unwrap();
    tokio::time::sleep(Duration::from_secs(60)).await;

    let attempts = running.shared.lock().unwrap().attempts.clone();
    assert!(attempts.len() >= 8, "{} attempts", attempts.len());
    let waits: Vec<Duration> = attempts.windows(2).map(|pair| pair[1] - pair[0]).collect();
    for (wait, base) in waits.iter().zip([1_u64, 2, 4, 4, 4]) {
        let base = Duration::from_secs(base);
        assert!(
            *wait >= base && *wait <= base + base / 2,
            "{wait:?} for {base:?}"
        );
    }
    assert_eq!(
        running
            .calls()
            .iter()
            .filter(|call| *call == "lost")
            .count(),
        1,
        "`lost` is called once per loss"
    );
    assert!(
        log.text()
            .contains("could not restore the realtime connection")
    );
    assert!(!running.task.is_finished());

    // An attempt that succeeds ends the waiting.
    let next = running.next_connection();
    tokio::time::sleep(Duration::from_secs(7)).await;
    next.send(Frame::Data(5)).unwrap();
    settle().await;
    assert_eq!(running.calls().last().map(String::as_str), Some("frame:5"));
    assert!(log.text().contains("the realtime connection is restored"));
}

#[tokio::test(start_paused = true)]
async fn transport_rt_8_a_command_during_the_wait_is_refused_and_not_kept() {
    let running = Running::start();
    running.frames.send(Frame::Lose).unwrap();
    settle().await;
    running.commands.send(Command::Named("a")).unwrap();
    settle().await;
    assert_eq!(
        running.calls().last().map(String::as_str),
        Some("refuse:Named(\"a\"):Transport")
    );

    let next = running.next_connection();
    tokio::time::sleep(Duration::from_secs(3)).await;
    next.send(Frame::Data(1)).unwrap();
    settle().await;
    let calls = running.calls();
    assert!(
        !calls.iter().any(|call| call.starts_with("command:")),
        "{calls:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn transport_rt_9_the_loop_ends_when_every_handle_is_gone() {
    // While serving a connection.
    let Running {
        shared,
        frames,
        commands,
        task,
    } = Running::start();
    drop(commands);
    settle().await;
    assert!(task.is_finished());
    assert_eq!(shared.lock().unwrap().calls, ["end:None"]);
    drop(frames);

    // While waiting to reconnect.
    let Running {
        shared,
        frames,
        commands,
        task,
    } = Running::start();
    frames.send(Frame::Lose).unwrap();
    settle().await;
    drop(commands);
    settle().await;
    assert!(task.is_finished());
    assert_eq!(
        shared.lock().unwrap().calls,
        ["lost", "connect", "end:None"]
    );
}

#[tokio::test(start_paused = true)]
async fn transport_rt_10_a_fatal_break_ends_the_loop_and_refuses_what_waits() {
    for cause in ["frame", "command", "wake", "connect"] {
        let running = Running::start_with(cause == "wake");
        match cause {
            "frame" => {
                running.frames.send(Frame::Fatal).unwrap();
                settle().await;
            }
            "command" => {
                // The two behind it are still waiting when it breaks.
                running.commands.send(Command::Fatal).unwrap();
                running.commands.send(Command::Named("a")).unwrap();
                running.commands.send(Command::Named("b")).unwrap();
                settle().await;
                let calls = running.calls();
                assert_eq!(
                    &calls[1..],
                    [
                        "end:Some(Configuration)",
                        "refuse:Named(\"a\"):Configuration",
                        "refuse:Named(\"b\"):Configuration"
                    ]
                );
            }
            "wake" => {
                running
                    .commands
                    .send(Command::WakeIn(Duration::from_secs(1)))
                    .unwrap();
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            _ => {
                running
                    .shared
                    .lock()
                    .unwrap()
                    .connects
                    .push_back(Err(Break::Fatal(fatal())));
                running.frames.send(Frame::Lose).unwrap();
                settle().await;
            }
        }
        assert!(running.task.is_finished(), "{cause}");
        let calls = running.calls();
        assert!(
            calls.contains(&"end:Some(Configuration)".to_owned()),
            "{cause}: {calls:?}"
        );
        assert!(
            running.commands.send(Command::Named("late")).is_err(),
            "{cause}"
        );
        // It does not reconnect.
        let attempts = running.shared.lock().unwrap().attempts.len();
        assert_eq!(attempts, usize::from(cause == "connect"), "{cause}");
    }
}

#[tokio::test(start_paused = true)]
async fn transport_rt_12_the_log_names_counts_and_kinds_but_not_messages() {
    let (log, _guard) = capture_log();
    let running = Running::start();
    running.frames.send(Frame::Lose).unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    running
        .shared
        .lock()
        .unwrap()
        .connects
        .push_back(Err(Break::Fatal(fatal())));
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert!(running.task.is_finished());

    let text = log.text();
    assert!(
        text.contains("the realtime connection was lost; reconnecting"),
        "{text}"
    );
    assert!(text.contains("subscribed=3"), "{text}");
    assert!(text.contains("failures=1"), "{text}");
    assert!(text.contains("delay_ms="), "{text}");
    assert!(text.contains("the realtime connection ended"), "{text}");
    assert!(text.contains("Configuration"), "{text}");
    assert!(!text.contains("secret-detail"), "{text}");
    assert!(!text.contains("Lose"), "{text}");
}
