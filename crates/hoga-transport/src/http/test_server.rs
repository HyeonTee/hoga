//! A fake server that counts the connections and requests it receives (ADR-0014).
//!
//! It handles only the parts of HTTP/1.1 that are needed. Each request gets the next scripted
//! reply in order, or the default reply when nothing is scripted.
//!
//! It is compiled only for tests: the broker crates turn on the `test-util` feature in their
//! development dependencies.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::missing_panics_doc,
    reason = "test support: a failure here should stop the test"
)]

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

/// What the server does for one request.
#[derive(Debug, Clone)]
pub enum Reply {
    /// Responds with a status code, extra headers and a body.
    Respond {
        /// The HTTP status.
        status: u16,
        /// Headers on top of `content-length` and `content-type`.
        headers: Vec<(&'static str, String)>,
        /// The body.
        body: Vec<u8>,
    },
    /// Waits, then responds.
    Delayed(Duration, Box<Reply>),
    /// Closes the connection without responding.
    Close,
    /// Keeps the connection open without responding.
    Stall,
    /// Responds, then closes the connection.
    ThenClose(Box<Reply>),
}

impl Reply {
    /// Responds with a status code and a body.
    #[must_use]
    pub fn json(status: u16, body: &str) -> Self {
        Self::Respond {
            status,
            headers: Vec::new(),
            body: body.as_bytes().to_vec(),
        }
    }

    /// Adds a response header.
    #[must_use]
    pub fn with_header(self, name: &'static str, value: &str) -> Self {
        match self {
            Self::Respond {
                status,
                mut headers,
                body,
            } => {
                headers.push((name, value.to_owned()));
                Self::Respond {
                    status,
                    headers,
                    body,
                }
            }
            other => other,
        }
    }

    /// Waits before responding.
    #[must_use]
    pub fn after(self, delay: Duration) -> Self {
        Self::Delayed(delay, Box::new(self))
    }

    /// Closes the connection after responding.
    #[must_use]
    pub fn then_close(self) -> Self {
        Self::ThenClose(Box::new(self))
    }
}

/// One request the server received.
#[derive(Debug, Clone)]
pub struct Received {
    /// The number of the connection this request arrived on, counted from 0.
    pub connection: usize,
    /// The HTTP method.
    pub method: String,
    /// The path and query string.
    pub target: String,
    /// Names are lowercased.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Vec<u8>,
}

impl Received {
    /// The value of a header. The name is given in lowercase.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

#[derive(Debug)]
struct State {
    /// The reply to a request nothing was scripted for.
    default: Reply,
    connections: AtomicUsize,
    open: AtomicUsize,
    responses: AtomicUsize,
    requests: Mutex<Vec<Received>>,
    script: Mutex<VecDeque<Reply>>,
}

/// The server. It stops when dropped.
#[derive(Debug)]
pub struct FakeServer {
    address: SocketAddr,
    state: Arc<State>,
    accept: JoinHandle<()>,
}

impl FakeServer {
    /// Starts a server on a loopback port. `default` is the reply to a request nothing was
    /// scripted for.
    pub async fn start(default: Reply) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let state = Arc::new(State {
            default,
            connections: AtomicUsize::new(0),
            open: AtomicUsize::new(0),
            responses: AtomicUsize::new(0),
            requests: Mutex::default(),
            script: Mutex::default(),
        });
        let accept = tokio::spawn({
            let state = Arc::clone(&state);
            async move {
                loop {
                    let Ok((stream, _)) = listener.accept().await else {
                        return;
                    };
                    let connection = state.connections.fetch_add(1, Ordering::SeqCst);
                    state.open.fetch_add(1, Ordering::SeqCst);
                    let state = Arc::clone(&state);
                    tokio::spawn(async move {
                        serve(stream, connection, &state).await;
                        state.open.fetch_sub(1, Ordering::SeqCst);
                    });
                }
            }
        });
        Self {
            address,
            state,
            accept,
        }
    }

    /// The address of the server.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    /// Adds replies to use, in order, for the next requests.
    pub fn script(&self, replies: impl IntoIterator<Item = Reply>) {
        self.state.script.lock().unwrap().extend(replies);
    }

    /// The number of connections received so far.
    #[must_use]
    pub fn connections(&self) -> usize {
        self.state.connections.load(Ordering::SeqCst)
    }

    /// The number of connections open now.
    #[must_use]
    pub fn open_connections(&self) -> usize {
        self.state.open.load(Ordering::SeqCst)
    }

    /// The number of responses written out in full so far.
    #[must_use]
    pub fn responses(&self) -> usize {
        self.state.responses.load(Ordering::SeqCst)
    }

    /// The requests received so far.
    #[must_use]
    pub fn requests(&self) -> Vec<Received> {
        self.state.requests.lock().unwrap().clone()
    }

    /// Waits until the condition holds. Fails if it does not hold within 2 seconds.
    pub async fn wait_until(&self, what: &str, condition: impl Fn(&Self) -> bool) {
        for _ in 0..400 {
            if condition(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("the awaited event did not happen: {what}");
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

async fn serve(mut stream: TcpStream, connection: usize, state: &State) {
    let mut buffer = Vec::new();
    loop {
        let Some(received) = read_request(&mut stream, &mut buffer, connection).await else {
            return;
        };
        state.requests.lock().unwrap().push(received);
        let reply = state
            .script
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| state.default.clone());
        if !perform(&mut stream, reply, state).await {
            return;
        }
    }
}

/// Carries out a reply. Returns true if the connection can still be used.
async fn perform(stream: &mut TcpStream, reply: Reply, state: &State) -> bool {
    let mut reply = reply;
    let mut close_after = false;
    loop {
        match reply {
            Reply::Delayed(delay, next) => {
                tokio::time::sleep(delay).await;
                reply = *next;
            }
            Reply::ThenClose(next) => {
                close_after = true;
                reply = *next;
            }
            Reply::Close => return false,
            Reply::Stall => {
                // Wait until the peer closes the connection.
                let mut sink = [0_u8; 64];
                while matches!(stream.read(&mut sink).await, Ok(n) if n > 0) {}
                return false;
            }
            Reply::Respond {
                status,
                headers,
                body,
            } => {
                // If the reply sets content-length itself, that value is used. Setting it
                // longer than the body makes a response whose body never fully arrives.
                let mut head = format!("HTTP/1.1 {status} X\r\n");
                if !headers.iter().any(|(name, _)| *name == "content-length") {
                    head.push_str(&format!("content-length: {}\r\n", body.len()));
                }
                for (name, value) in headers {
                    head.push_str(&format!("{name}: {value}\r\n"));
                }
                if close_after {
                    head.push_str("connection: close\r\n");
                }
                head.push_str("\r\n");
                if stream.write_all(head.as_bytes()).await.is_err()
                    || stream.write_all(&body).await.is_err()
                    || stream.flush().await.is_err()
                {
                    return false;
                }
                state.responses.fetch_add(1, Ordering::SeqCst);
                return !close_after;
            }
        }
    }
}

/// Reads one request. Returns `None` if the connection was closed or the request is malformed.
async fn read_request(
    stream: &mut TcpStream,
    buffer: &mut Vec<u8>,
    connection: usize,
) -> Option<Received> {
    let head_end = loop {
        if let Some(position) = find(buffer, b"\r\n\r\n") {
            break position;
        }
        let mut chunk = [0_u8; 4096];
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
    };

    let head = String::from_utf8(buffer[..head_end].to_vec()).ok()?;
    let mut lines = head.split("\r\n");
    let mut request_line = lines.next()?.split(' ');
    let method = request_line.next()?.to_owned();
    let target = request_line.next()?.to_owned();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    let length: usize = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .and_then(|(_, value)| value.parse().ok())
        .unwrap_or(0);

    let body_start = head_end + 4;
    while buffer.len() < body_start + length {
        let mut chunk = [0_u8; 4096];
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
    let body = buffer[body_start..body_start + length].to_vec();
    buffer.drain(..body_start + length);

    Some(Received {
        connection,
        method,
        target,
        headers,
        body,
    })
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}
