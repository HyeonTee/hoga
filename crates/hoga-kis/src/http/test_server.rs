//! 받은 연결 수와 요청 수를 세는 가짜 서버 (ADR-0014).
//!
//! HTTP/1.1의 필요한 부분만 다룬다. 요청마다 미리 정해 둔 응답을 차례로 돌려주고,
//! 정해 둔 것이 없으면 기본 응답을 돌려준다.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

/// 요청 하나에 대해 서버가 할 일.
#[derive(Debug, Clone)]
pub(crate) enum Reply {
    /// 상태 코드, 추가 헤더, 본문으로 응답한다.
    Respond {
        status: u16,
        headers: Vec<(&'static str, String)>,
        body: Vec<u8>,
    },
    /// 기다린 뒤 응답한다.
    Delayed(Duration, Box<Reply>),
    /// 응답하지 않고 연결을 끊는다.
    Close,
    /// 응답하지 않고 연결을 열어 둔다.
    Stall,
    /// 응답을 보낸 뒤 연결을 끊는다.
    ThenClose(Box<Reply>),
}

impl Reply {
    pub(crate) fn json(status: u16, body: &str) -> Self {
        Self::Respond {
            status,
            headers: Vec::new(),
            body: body.as_bytes().to_vec(),
        }
    }

    pub(crate) fn ok() -> Self {
        Self::json(
            200,
            r#"{"rt_cd":"0","msg_cd":"MCA00000","msg1":"ok","output":{"n":1}}"#,
        )
    }

    pub(crate) fn with_header(self, name: &'static str, value: &str) -> Self {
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

    pub(crate) fn after(self, delay: Duration) -> Self {
        Self::Delayed(delay, Box::new(self))
    }

    pub(crate) fn then_close(self) -> Self {
        Self::ThenClose(Box::new(self))
    }
}

/// 서버가 받은 요청 하나.
#[derive(Debug, Clone)]
pub(crate) struct Received {
    /// 이 요청이 들어온 연결의 번호. 0부터 센다.
    pub(crate) connection: usize,
    pub(crate) method: String,
    /// 경로와 쿼리 문자열.
    pub(crate) target: String,
    /// 이름은 소문자로 바꿔 둔다.
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
}

impl Received {
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

#[derive(Default)]
struct State {
    connections: AtomicUsize,
    open: AtomicUsize,
    responses: AtomicUsize,
    requests: Mutex<Vec<Received>>,
    script: Mutex<VecDeque<Reply>>,
}

pub(crate) struct FakeServer {
    address: SocketAddr,
    state: Arc<State>,
    accept: JoinHandle<()>,
}

impl FakeServer {
    pub(crate) async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let state = Arc::new(State::default());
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

    pub(crate) fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    /// 다음 요청들에 차례로 쓸 응답을 더한다.
    pub(crate) fn script(&self, replies: impl IntoIterator<Item = Reply>) {
        self.state.script.lock().unwrap().extend(replies);
    }

    /// 지금까지 받은 연결의 수.
    pub(crate) fn connections(&self) -> usize {
        self.state.connections.load(Ordering::SeqCst)
    }

    /// 지금 열려 있는 연결의 수.
    pub(crate) fn open_connections(&self) -> usize {
        self.state.open.load(Ordering::SeqCst)
    }

    /// 지금까지 끝까지 써 보낸 응답의 수.
    pub(crate) fn responses(&self) -> usize {
        self.state.responses.load(Ordering::SeqCst)
    }

    pub(crate) fn requests(&self) -> Vec<Received> {
        self.state.requests.lock().unwrap().clone()
    }

    /// 조건이 참이 될 때까지 기다린다. 2초 안에 참이 되지 않으면 실패한다.
    pub(crate) async fn wait_until(&self, what: &str, condition: impl Fn(&Self) -> bool) {
        for _ in 0..400 {
            if condition(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("기다리던 일이 일어나지 않았다: {what}");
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
            .unwrap_or_else(Reply::ok);
        if !perform(&mut stream, reply, state).await {
            return;
        }
    }
}

/// 응답을 수행한다. 연결을 계속 쓸 수 있으면 참이다.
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
                // 상대가 끊을 때까지 기다린다.
                let mut sink = [0_u8; 64];
                while matches!(stream.read(&mut sink).await, Ok(n) if n > 0) {}
                return false;
            }
            Reply::Respond {
                status,
                headers,
                body,
            } => {
                // 응답이 content-length를 직접 정하면 그 값을 쓴다. 본문보다 길게 정하면
                // 본문이 다 오지 않는 응답이 된다.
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

/// 요청 하나를 읽는다. 연결이 닫혔거나 요청이 깨졌으면 `None`이다.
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
