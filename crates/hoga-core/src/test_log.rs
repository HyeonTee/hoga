//! 테스트에서 `tracing` 기록을 모으는 도구.
//!
//! 구독자는 프로세스 전역으로 하나만 두고, 기록은 그것을 남긴 스레드의 버퍼에 쌓는다.
//! 스레드마다 구독자를 따로 두면 `tracing`이 기록 여부를 전역으로 캐시하는 탓에, 다른
//! 스레드가 먼저 지나간 자리의 기록을 놓칠 수 있다.

use std::cell::RefCell;
use std::io;
use std::sync::Once;

use tracing_subscriber::fmt::format::FmtSpan;

thread_local! {
    /// 이 스레드에서 모으는 중이면 그 기록.
    static BUFFER: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
}

struct ThreadWriter;

impl io::Write for ThreadWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        BUFFER.with_borrow_mut(|buffer| {
            if let Some(buffer) = buffer {
                buffer.extend_from_slice(bytes);
            }
        });
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 모은 기록을 읽는 손잡이.
pub(crate) struct Log;

impl Log {
    /// 이 스레드에서 지금까지 모은 기록.
    pub(crate) fn text(&self) -> String {
        BUFFER.with_borrow(|buffer| String::from_utf8(buffer.clone().unwrap_or_default()).unwrap())
    }
}

/// 살아 있는 동안만 기록을 모은다.
pub(crate) struct LogGuard;

impl Drop for LogGuard {
    fn drop(&mut self) {
        BUFFER.set(None);
    }
}

/// 이 스레드의 `tracing` 기록을 모으기 시작한다. 돌려준 값이 살아 있는 동안만 모은다.
///
/// 한 스레드에서 도는 런타임(`#[tokio::test]`의 기본값)에서만 쓴다. 다른 스레드에서 남긴
/// 기록은 모이지 않는다.
pub(crate) fn capture_log() -> (Log, LogGuard) {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_span_events(FmtSpan::CLOSE)
            .with_ansi(false)
            .with_writer(|| ThreadWriter)
            .finish();
        tracing::subscriber::set_global_default(subscriber)
            .expect("전역 구독자를 다른 곳에서 이미 설치했다");
    });
    BUFFER.set(Some(Vec::new()));
    (Log, LogGuard)
}
