//! Tests for the client and its builder. `toss_client_N` in a name refers to `TOSS-CLIENT-N` in
//! the spec.
//!
//! What must not compile is checked by the `compile_fail` examples in the public docs.

use std::sync::atomic::{AtomicUsize, Ordering};

use hoga_core::RateLimit;

use super::*;
use crate::http::test_server::{FakeServer, Reply, ok};
use crate::http::{ApiGroup, Path};
use crate::test_log::capture_log;

pub(crate) const CLIENT_SECRET: &str = "client-secret-that-must-never-be-logged";
pub(crate) const TOKEN: &str = "tsat_live_token-body-that-must-never-be-logged";

const BAD_SECRET: &str =
    r#"{"error":"invalid_client","error_description":"클라이언트 인증에 실패했습니다"}"#;
const NOT_ALLOWED: &str =
    r#"{"error":"access_denied","error_description":"허용되지 않은 IP입니다"}"#;

/// An issuance response for a token that lives one day.
pub(crate) fn issued() -> Reply {
    Reply::json(
        200,
        &format!(r#"{{"access_token":"{TOKEN}","token_type":"Bearer","expires_in":86400}}"#),
    )
}

/// Uses a different client ID for each test, because the registry is global to the process.
fn credentials() -> Credentials {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = NEXT.fetch_add(1, Ordering::SeqCst);
    Credentials::live(format!("tsck_live_client-test-{unique}"), CLIENT_SECRET).unwrap()
}

/// The token the client is using now.
async fn token_of<M: LiveMode>(toss: &Toss<M>) -> String {
    let header = toss.inner.tokens.authorization().await.unwrap();
    header
        .to_str()
        .unwrap()
        .strip_prefix("Bearer ")
        .unwrap()
        .to_owned()
}

pub(crate) fn viewer(
    server: &FakeServer,
) -> TossBuilder<LiveReadOnly, HasCredentials, NoTokenStore> {
    Toss::builder()
        .live()
        .credentials(credentials())
        .base_url(server.url())
}

pub(crate) fn trader(
    server: &FakeServer,
) -> TossBuilder<LiveTrading, HasCredentials, NoTokenStore> {
    Toss::builder()
        .live()
        .allow_live_orders()
        .credentials(credentials())
        .base_url(server.url())
}

fn prices() -> Request<Query> {
    Request::get(
        Path::fixed("/api/v1/prices"),
        ApiGroup::MarketData,
        vec![("symbols", "005930".to_owned())],
    )
}

fn assert_no_secrets(text: &str) {
    for secret in ["tsck_live_client-test", CLIENT_SECRET, TOKEN, "tsat_live"] {
        assert!(!text.contains(secret), "{secret} was exposed: {text}");
    }
}

fn system_clock() -> Arc<dyn Clock> {
    Arc::new(SystemClock)
}

// ---- Modes ----

#[test]
fn toss_client_1_the_builder_starts_without_a_mode_and_moves_up_step_by_step() {
    let none = format!("{:?}", Toss::builder());
    let live = format!("{:?}", Toss::builder().live());
    let trading = format!("{:?}", Toss::builder().live().allow_live_orders());

    assert!(none.contains("mode: \"NoMode\""), "{none}");
    assert!(live.contains("mode: \"LiveReadOnly\""), "{live}");
    assert!(trading.contains("mode: \"LiveTrading\""), "{trading}");
}

#[test]
fn toss_client_5_both_modes_use_the_same_address_and_token_name() {
    let credentials = credentials();
    let viewer = Toss::builder()
        .live()
        .credentials(credentials.clone())
        .token_in_memory()
        .assemble(system_clock())
        .unwrap();
    let trader = Toss::builder()
        .live()
        .allow_live_orders()
        .credentials(credentials)
        .token_in_memory()
        .assemble(system_clock())
        .unwrap();

    let (viewer, trader) = (format!("{viewer:?}"), format!("{trader:?}"));
    for shown in [&viewer, &trader] {
        assert!(shown.contains("https://openapi.tossinvest.com/"), "{shown}");
        assert!(shown.contains("toss-live-"), "{shown}");
    }
    assert_eq!(viewer.replace("LiveReadOnly", "LiveTrading"), trader);
}

#[tokio::test]
async fn toss_client_6_a_client_that_may_order_sends_a_mutation_once() {
    fn can_order<M: OrdersAllowed + LiveMode>(_: &Toss<M>) {}
    let server = FakeServer::start().await;
    server.script([issued(), ok(), ok()]);
    let toss = trader(&server)
        .rate_limiter(RateLimiter::unlimited())
        .token_in_memory()
        .build()
        .await
        .unwrap();
    can_order(&toss);
    let request = Request::post(
        Path::fixed("/api/v1/orders"),
        ApiGroup::Order,
        &serde_json::json!({"symbol": "005930"}),
    )
    .unwrap();

    let raw = toss.mutate(request).await.unwrap();
    // The query path exists in both modes.
    toss.read_only().query(prices()).await.unwrap();

    assert_eq!(raw.result::<serde_json::Value>().unwrap()["n"], 1);
    let requests = server.requests();
    let methods: Vec<_> = requests
        .iter()
        .map(|request| request.method.as_str())
        .collect();
    assert_eq!(methods, ["POST", "POST", "GET"]);
}

#[test]
fn toss_client_7_read_only_shares_everything_and_sends_nothing() {
    let trading = Toss::builder()
        .live()
        .allow_live_orders()
        .credentials(credentials())
        .token_in_memory()
        .assemble(system_clock())
        .unwrap();

    let viewer: Toss<LiveReadOnly> = trading.read_only();

    assert!(Arc::ptr_eq(&trading.inner, &viewer.inner));
    assert!(format!("{viewer:?}").contains("LiveReadOnly"));
}

// ---- Builder ----

#[tokio::test]
async fn toss_client_13_token_cache_dir_keeps_the_token_in_a_file() {
    let server = FakeServer::start().await;
    server.script([issued()]);
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("tokens");
    let credentials = credentials();
    let build = || {
        Toss::builder()
            .live()
            .credentials(credentials.clone())
            .base_url(server.url())
            .token_cache_dir(&cache)
            .unwrap()
            .build()
    };

    let first = build().await.unwrap();
    drop(first);
    // As if the process had been restarted, build again with the same directory after the
    // state was dropped.
    build().await.unwrap();

    assert_eq!(
        server.requests().len(),
        1,
        "the second build used the token in the file"
    );
    let files: Vec<_> = std::fs::read_dir(&cache).unwrap().collect();
    assert_eq!(files.len(), 1);
}

#[tokio::test]
async fn toss_client_14_settings_are_checked_when_building() {
    let server = FakeServer::start().await;
    let invalid = [
        viewer(&server).base_url("http://example.com"),
        viewer(&server).base_url("not a url"),
        viewer(&server).connect_timeout(Duration::ZERO),
        viewer(&server).request_timeout(Duration::ZERO),
        viewer(&server).token_refresh_margin(Duration::from_secs(6 * 60 * 60)),
    ];

    for builder in invalid {
        let error = builder.token_in_memory().build().await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Configuration, "{error}");
    }

    assert!(
        server.requests().is_empty(),
        "it was detected before any request was sent"
    );
}

#[tokio::test]
async fn toss_client_14_a_margin_just_under_six_hours_is_accepted() {
    let server = FakeServer::start().await;
    server.script([issued()]);

    viewer(&server)
        .token_refresh_margin(Duration::from_secs(6 * 60 * 60 - 1))
        .token_in_memory()
        .build()
        .await
        .unwrap();
}

#[tokio::test]
async fn toss_client_16_a_given_rate_limiter_replaces_the_shared_ones() {
    let server = FakeServer::start().await;
    server.script([issued()]);
    let interval = Duration::from_millis(300);
    let limiter = RateLimiter::isolated(RateLimit::every(interval).unwrap());
    // Use up the first turn in advance. If this limiter is used, the issuance request waits
    // for the next turn.
    limiter.acquire(hoga_core::Priority::Normal).await.unwrap();
    let started = std::time::Instant::now();

    // Issuance waits for its turn even when the limiter is set to reject, because no request
    // can go out without a token (TRANSPORT-AUTH-16).
    let toss = viewer(&server)
        .rate_limiter(limiter.when_limited(WhenLimited::Reject))
        .token_in_memory()
        .build()
        .await
        .unwrap();

    assert!(started.elapsed() >= interval - Duration::from_millis(50));
    assert_eq!(server.requests().len(), 1);
    // Every group goes through the one limiter: a query right after is turned away.
    let error = toss.query(prices()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::RateLimited);
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn toss_http_64_clients_of_the_same_client_share_the_limiter_of_a_group() {
    let server = FakeServer::start().await;
    server.script([issued()]);
    let credentials = credentials();
    let build = || {
        Toss::builder()
            .live()
            .credentials(credentials.clone())
            .base_url(server.url())
            .when_limited(WhenLimited::Reject)
            .token_in_memory()
            .build()
    };
    let (one, two) = (build().await.unwrap(), build().await.unwrap());
    let accounts = || {
        Request::get(
            Path::fixed("/api/v1/accounts"),
            ApiGroup::Account,
            Vec::new(),
        )
    };

    // `ACCOUNT` allows one call a second, and the two clients count together.
    one.query(accounts()).await.unwrap();
    let error = two.query(accounts()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::RateLimited);
    // Another group is not held up by it.
    two.query(prices()).await.unwrap();
}

#[tokio::test]
async fn toss_client_17_debug_output_shows_no_secrets() {
    let server = FakeServer::start().await;
    server.script([issued()]);
    let builder = viewer(&server).token_in_memory();
    let before = format!("{builder:?} {:?}", Toss::builder());

    let toss = builder.build().await.unwrap();
    let after = format!("{toss:?}");

    assert_no_secrets(&before);
    assert_no_secrets(&after);
    assert!(
        before.contains("LiveReadOnly") && before.contains("HasCredentials"),
        "{before}"
    );
    assert!(
        after.contains("LiveReadOnly") && after.contains("toss-live-"),
        "{after}"
    );
}

#[test]
fn toss_client_17_debug_output_shows_no_credentials_in_the_address() {
    let builder = Toss::builder()
        .live()
        .credentials(credentials())
        .base_url("https://user:hunter2@example.com");
    let valid = Toss::builder().base_url("https://example.com:8443");

    let shown = format!("{builder:?}");

    assert!(!shown.contains("hunter2"), "{shown}");
    assert!(shown.contains("<invalid address>"), "{shown}");
    assert!(format!("{valid:?}").contains("https://example.com:8443/"));
}

// ---- build() ----

#[tokio::test]
async fn toss_client_20_build_returns_after_getting_a_token() {
    let server = FakeServer::start().await;
    server.script([issued()]);

    let toss = viewer(&server).token_in_memory().build().await.unwrap();

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].target, "/oauth2/token");
    assert_eq!(token_of(&toss).await, TOKEN);
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn toss_client_21_build_reports_why_it_got_no_token() {
    let cases = [
        (Reply::json(401, BAD_SECRET), ErrorKind::Auth),
        (Reply::json(403, NOT_ALLOWED), ErrorKind::Auth),
        (Reply::json(429, ""), ErrorKind::RateLimited),
        (Reply::Close, ErrorKind::Transport),
    ];

    for (reply, kind) in cases {
        let server = FakeServer::start().await;
        server.script([reply]);

        let error = viewer(&server).token_in_memory().build().await.unwrap_err();

        assert_eq!(error.kind(), kind, "{error}");
        assert_no_secrets(&format!("{error} {error:?}"));
    }
}

#[tokio::test]
async fn toss_client_22_a_second_client_for_the_same_client_does_not_issue_again() {
    let server = FakeServer::start().await;
    server.script([issued()]);
    let credentials = credentials();

    let first = Toss::builder()
        .live()
        .credentials(credentials.clone())
        .base_url(server.url())
        .token_in_memory()
        .build()
        .await
        .unwrap();
    // The two modes share the token as well (TOSS-AUTH-40).
    let second = Toss::builder()
        .live()
        .allow_live_orders()
        .credentials(credentials)
        .base_url(server.url())
        .token_in_memory()
        .build()
        .await
        .unwrap();

    assert_eq!(server.requests().len(), 1);
    assert!(!Arc::ptr_eq(&first.inner, &second.inner));
    assert_eq!(token_of(&second).await, TOKEN);
}

#[tokio::test]
async fn toss_auth_58_the_same_client_with_another_secret_is_refused() {
    let server = FakeServer::start().await;
    server.script([issued()]);
    let credentials = credentials();
    let _first = Toss::builder()
        .live()
        .credentials(credentials.clone())
        .base_url(server.url())
        .token_in_memory()
        .build()
        .await
        .unwrap();
    let keys = credentials.into_keys();
    let other = Credentials::live(keys.client_id(), "another-secret").unwrap();

    let error = Toss::builder()
        .live()
        .credentials(other)
        .base_url(server.url())
        .token_in_memory()
        .build()
        .await
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Configuration);
    assert!(!format!("{error} {error:?}").contains("another-secret"));
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn toss_client_22_a_different_client_or_address_issues_its_own_token() {
    let server = FakeServer::start().await;
    let other = FakeServer::start().await;
    server.script([issued(), issued()]);
    other.script([issued()]);
    let credentials = credentials();

    let _one = Toss::builder()
        .live()
        .credentials(credentials.clone())
        .base_url(server.url())
        .token_in_memory()
        .build()
        .await
        .unwrap();
    let _two = viewer(&server).token_in_memory().build().await.unwrap();
    let _same_client_elsewhere = Toss::builder()
        .live()
        .credentials(credentials)
        .base_url(other.url())
        .token_in_memory()
        .build()
        .await
        .unwrap();

    assert_eq!(server.requests().len(), 2);
    assert_eq!(other.requests().len(), 1);
}

#[tokio::test]
async fn toss_client_23_only_a_live_trading_client_is_warned_about() {
    let server = FakeServer::start().await;
    server.script([issued(), issued()]);
    let (log, _guard) = capture_log();

    viewer(&server).token_in_memory().build().await.unwrap();
    assert!(!log.text().contains("WARN"), "{}", log.text());

    trader(&server).token_in_memory().build().await.unwrap();
    let text = log.text();
    assert!(
        text.contains("WARN") && text.contains("allowed to place live orders"),
        "{text}"
    );
    assert_no_secrets(&text);
}

#[test]
fn toss_client_24_build_outside_a_runtime_is_a_configuration_error() {
    let builder = Toss::builder()
        .live()
        .credentials(credentials())
        .token_in_memory();

    // Poll the future just once, without tokio.
    let waker = std::task::Waker::noop();
    let mut context = std::task::Context::from_waker(waker);
    let mut build = std::pin::pin!(builder.build());
    let std::task::Poll::Ready(result) = build.as_mut().poll(&mut context) else {
        panic!("it waited although there is no runtime");
    };

    assert_eq!(result.unwrap_err().kind(), ErrorKind::Configuration);
}

// ---- Client ----

#[tokio::test]
async fn toss_client_30_clones_share_the_client() {
    let server = FakeServer::start().await;
    server.script([issued()]);
    let toss = viewer(&server).token_in_memory().build().await.unwrap();

    let clone = toss.clone();

    assert!(Arc::ptr_eq(&toss.inner, &clone.inner));
}

#[tokio::test]
async fn toss_client_31_dropping_every_clone_releases_the_shared_state() {
    let server = FakeServer::start().await;
    server.script([issued()]);
    let credentials = credentials();
    let build = || {
        Toss::builder()
            .live()
            .credentials(credentials.clone())
            .base_url(server.url())
            .token_in_memory()
            .build()
    };

    let toss = build().await.unwrap();
    let clone = toss.clone();
    drop(toss);
    drop(clone);
    // The token in memory is gone with the state, so the next client has to issue one. The
    // issuance interval belongs to the key and is still in force (TRANSPORT-AUTH-59).
    let error = build().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::RateLimited);
    assert_eq!(server.requests().len(), 1);
}

#[test]
fn toss_client_32_the_client_and_build_are_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    fn assert_send<T: Send>(_: &T) {}

    assert_send_sync::<Toss<LiveReadOnly>>();
    assert_send_sync::<Toss<LiveTrading>>();
    assert_send_sync::<TossBuilder<LiveReadOnly, HasCredentials, HasTokenStore>>();
    let builder = Toss::builder()
        .live()
        .credentials(credentials())
        .token_in_memory();
    assert_send(&builder.build());
}
