//! The fake server the tests of this crate run against (ADR-0014). The server itself is
//! shared (`hoga_transport::http::test_server`); this adds the reply that this broker counts
//! as a success.

use std::ops::Deref;

use hoga_transport::http::test_server as shared;
pub(crate) use hoga_transport::http::test_server::{Received, Reply};

/// A success with a small body.
pub(crate) fn ok() -> Reply {
    Reply::json(
        200,
        r#"{"output":{"n":1},"return_code":0,"return_msg":"정상적으로 처리되었습니다"}"#,
    )
}

/// A fake server that answers with [`ok`] when nothing is scripted.
pub(crate) struct FakeServer(shared::FakeServer);

impl FakeServer {
    pub(crate) async fn start() -> Self {
        Self(shared::FakeServer::start(ok()).await)
    }

    /// Waits until the condition holds. Fails if it does not hold within 2 seconds.
    pub(crate) async fn wait_until(&self, what: &str, condition: impl Fn(&Self) -> bool) {
        self.0.wait_until(what, |_| condition(self)).await;
    }
}

impl Deref for FakeServer {
    type Target = shared::FakeServer;

    fn deref(&self) -> &shared::FakeServer {
        &self.0
    }
}
