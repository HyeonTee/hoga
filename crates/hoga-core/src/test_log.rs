//! A helper that captures `tracing` output in tests.
//!
//! There is one subscriber for the whole process, and each event goes into the buffer of the
//! thread that emitted it. With one subscriber per thread, events could be missed at a
//! callsite another thread reached first, because `tracing` caches globally whether a
//! callsite is enabled.

use std::cell::RefCell;
use std::io;
use std::sync::Once;

use tracing_subscriber::fmt::format::FmtSpan;

thread_local! {
    /// The captured output, while this thread is capturing.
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

/// A handle for reading the captured output.
pub(crate) struct Log;

impl Log {
    /// Everything captured on this thread so far.
    pub(crate) fn text(&self) -> String {
        BUFFER.with_borrow(|buffer| String::from_utf8(buffer.clone().unwrap_or_default()).unwrap())
    }
}

/// Output is captured only while this value is alive.
pub(crate) struct LogGuard;

impl Drop for LogGuard {
    fn drop(&mut self) {
        BUFFER.set(None);
    }
}

/// Starts capturing this thread's `tracing` output. Capturing lasts while the returned guard
/// is alive.
///
/// Use this only on a single-threaded runtime (the default for `#[tokio::test]`). Output
/// emitted on other threads is not captured.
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
            .expect("a global subscriber was already installed elsewhere");
    });
    BUFFER.set(Some(Vec::new()));
    (Log, LogGuard)
}
