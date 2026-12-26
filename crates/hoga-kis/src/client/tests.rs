//! Tests for the client and its builder. `kis_client_N` in a name refers to `KIS-CLIENT-N` in
//! the spec.
//!
//! What must not compile is checked by the `compile_fail` examples in the public docs.

use std::num::NonZeroU32;
use std::sync::atomic::{AtomicUsize, Ordering};

use hoga_core::OrdersAllowed;
use hoga_core::mode::Environment;

use super::*;
use crate::http::test_server::{FakeServer, Reply, ok};
use crate::test_log::capture_log;

pub(crate) const APP_SECRET: &str = "app-secret-that-must-never-be-logged";
const TOKEN: &str = "eyJ0eXAiOiJKV1QiLCJhbGciOiJIUzUxMiJ9.token-body.signature";

const BAD_SECRET: &str =
    r#"{"error_description":"유효하지 않은 AppSecret입니다.","error_code":"EGW00105"}"#;
const ISSUE_LIMITED: &str = r#"{"error_description":"접근토큰 발급 잠시 후 다시 시도하세요(1분당 1회)","error_code":"EGW00133"}"#;

/// An issuance response for a token that expires one day from now.
pub(crate) fn issued() -> Reply {
    let tomorrow = jiff::Timestamp::now() + Duration::from_secs(24 * 60 * 60);
    let local = jiff::tz::offset(9).to_datetime(tomorrow);
    let expires = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        local.year(),
        local.month(),
        local.day(),
        local.hour(),
        local.minute(),
        local.second()
    );
    Reply::json(
        200,
        &format!(
            r#"{{"access_token":"{TOKEN}","access_token_token_expired":"{expires}","token_type":"Bearer","expires_in":86400}}"#
        ),
    )
}

/// Uses a different app key for each test, because the registry is global to the process.
fn credentials<E: Environment>() -> Credentials<E> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = NEXT.fetch_add(1, Ordering::SeqCst);
    Credentials::checked(format!("PSclient-test-app-key-{unique}"), APP_SECRET).unwrap()
}

/// The token the client is using now.
async fn token_of<M: Mode>(kis: &Kis<M>) -> String {
    let header = kis.inner.tokens.authorization().await.unwrap();
    header
        .to_str()
        .unwrap()
        .strip_prefix("Bearer ")
        .unwrap()
        .to_owned()
}

pub(crate) fn paper(server: &FakeServer) -> KisBuilder<Paper, HasCredentials, NoTokenStore> {
    Kis::builder()
        .credentials(credentials())
        .base_url(server.url())
}

/// A live client without order permission, pointed at the fake server.
pub(crate) fn live(server: &FakeServer) -> KisBuilder<LiveReadOnly, HasCredentials, NoTokenStore> {
    Kis::builder()
        .live()
        .credentials(credentials())
        .base_url(server.url())
}

/// A live client with order permission, pointed at the fake server.
pub(crate) fn live_trading(
    server: &FakeServer,
) -> KisBuilder<LiveTrading, HasCredentials, NoTokenStore> {
    Kis::builder()
        .live()
        .allow_live_orders()
        .credentials(credentials())
        .base_url(server.url())
}

fn assert_no_secrets(text: &str) {
    for secret in ["PSclient-test-app-key", APP_SECRET, TOKEN, "eyJ0"] {
        assert!(!text.contains(secret), "{secret} was exposed: {text}");
    }
}

// ---- Modes ----

#[test]
fn kis_client_1_the_builder_starts_in_paper_and_moves_up_step_by_step() {
    fn mode_of<M: Mode, C, S>(_: &KisBuilder<M, C, S>) -> &'static str {
        M::NAME
    }

    assert_eq!(mode_of(&Kis::builder()), "Paper");
    assert_eq!(mode_of(&Kis::builder().live()), "LiveReadOnly");
    assert_eq!(
        mode_of(&Kis::builder().live().allow_live_orders()),
        "LiveTrading"
    );
}

#[test]
fn kis_client_5_the_default_address_follows_the_mode() {
    let build = |live: bool| {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        if live {
            let builder = Kis::builder()
                .live()
                .credentials(credentials())
                .token_in_memory();
            format!("{:?}", builder.assemble(clock).unwrap())
        } else {
            let builder = Kis::builder().credentials(credentials()).token_in_memory();
            format!("{:?}", builder.assemble(clock).unwrap())
        }
    };

    let paper = build(false);
    let live = build(true);

    assert!(
        paper.contains("https://openapivts.koreainvestment.com:29443/"),
        "{paper}"
    );
    assert!(paper.contains("kis-paper-"), "{paper}");
    assert!(
        live.contains("https://openapi.koreainvestment.com:9443/"),
        "{live}"
    );
    assert!(live.contains("kis-live-"), "{live}");
}

#[test]
fn kis_client_6_orders_are_allowed_in_paper_and_live_trading_only() {
    fn can_order<M: OrdersAllowed>(_: &Kis<M>) {}
    let clock = || -> Arc<dyn Clock> { Arc::new(SystemClock) };

    let paper = Kis::builder()
        .credentials(credentials())
        .token_in_memory()
        .assemble(clock())
        .unwrap();
    let trading = Kis::builder()
        .live()
        .allow_live_orders()
        .credentials(credentials())
        .token_in_memory()
        .assemble(clock())
        .unwrap();

    can_order(&paper);
    can_order(&trading);
}

#[test]
fn kis_client_7_read_only_shares_everything_and_sends_nothing() {
    let trading = Kis::builder()
        .live()
        .allow_live_orders()
        .credentials(credentials())
        .token_in_memory()
        .assemble(Arc::new(SystemClock))
        .unwrap();

    let viewer: Kis<LiveReadOnly> = trading.read_only();

    assert!(Arc::ptr_eq(&trading.inner, &viewer.inner));
    assert!(format!("{viewer:?}").contains("LiveReadOnly"));
}

// ---- Builder ----

#[tokio::test]
async fn kis_client_13_token_cache_dir_keeps_the_token_in_a_file() {
    let server = FakeServer::start().await;
    server.script([issued()]);
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("tokens");
    let credentials = credentials();

    let first = Kis::builder()
        .credentials(credentials.clone())
        .base_url(server.url())
        .token_cache_dir(&cache)
        .unwrap()
        .build()
        .await
        .unwrap();
    drop(first);

    // As if the process had been restarted, build again with the same directory after the
    // state was dropped.
    Kis::builder()
        .credentials(credentials)
        .base_url(server.url())
        .token_cache_dir(&cache)
        .unwrap()
        .build()
        .await
        .unwrap();

    assert_eq!(
        server.requests().len(),
        1,
        "the second build used the token in the file"
    );
    let files: Vec<_> = std::fs::read_dir(&cache).unwrap().collect();
    assert_eq!(files.len(), 1);
}

#[tokio::test]
async fn kis_client_14_settings_are_checked_when_building() {
    let server = FakeServer::start().await;
    let invalid = [
        paper(&server).base_url("http://example.com"),
        paper(&server).base_url("not a url"),
        paper(&server).connect_timeout(Duration::ZERO),
        paper(&server).request_timeout(Duration::ZERO),
        paper(&server).token_refresh_margin(Duration::from_secs(6 * 60 * 60)),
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
async fn kis_client_14_a_margin_just_under_six_hours_is_accepted() {
    let server = FakeServer::start().await;
    server.script([issued()]);

    paper(&server)
        .token_refresh_margin(Duration::from_secs(6 * 60 * 60 - 1))
        .token_in_memory()
        .build()
        .await
        .unwrap();
}

#[tokio::test]
async fn kis_client_15_a_faster_rate_limit_than_the_default_is_warned_about() {
    let server = FakeServer::start().await;
    server.script([issued(), issued()]);
    let (log, _guard) = capture_log();

    paper(&server)
        .rate_limit(RateLimit::every(Duration::from_secs(2)).unwrap())
        .token_in_memory()
        .build()
        .await
        .unwrap();
    assert!(!log.text().contains("WARN"), "{}", log.text());

    paper(&server)
        .rate_limit(RateLimit::per_second(NonZeroU32::new(2).unwrap()))
        .token_in_memory()
        .build()
        .await
        .unwrap();
    let text = log.text();
    assert!(
        text.contains("WARN") && text.contains("shorter than the default"),
        "{text}"
    );
}

#[tokio::test]
async fn kis_client_16_a_given_rate_limiter_replaces_the_shared_one() {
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
    paper(&server)
        .rate_limiter(limiter.when_limited(WhenLimited::Reject))
        .token_in_memory()
        .build()
        .await
        .unwrap();

    assert!(started.elapsed() >= interval - Duration::from_millis(50));
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn kis_client_17_debug_output_shows_no_secrets() {
    let server = FakeServer::start().await;
    server.script([issued()]);
    let builder = paper(&server).token_in_memory();
    let before = format!("{builder:?} {:?}", Kis::builder());

    let kis = builder.build().await.unwrap();
    let after = format!("{kis:?}");

    assert_no_secrets(&before);
    assert_no_secrets(&after);
    assert!(
        before.contains("Paper") && before.contains("HasCredentials"),
        "{before}"
    );
    assert!(
        after.contains("Paper") && after.contains("kis-paper-"),
        "{after}"
    );
}

#[tokio::test]
async fn kis_client_17_debug_output_shows_no_credentials_in_the_address() {
    let builder = Kis::builder()
        .credentials(credentials())
        .base_url("https://user:hunter2@example.com");
    let valid = Kis::builder().base_url("https://example.com:8443");

    let shown = format!("{builder:?}");

    assert!(!shown.contains("hunter2"), "{shown}");
    assert!(shown.contains("<invalid address>"), "{shown}");
    assert!(format!("{valid:?}").contains("https://example.com:8443/"));
}

#[test]
fn kis_client_18_the_official_address_of_the_other_environment_is_rejected() {
    let clock = || -> Arc<dyn Clock> { Arc::new(SystemClock) };
    let paper_to_live = Kis::builder()
        .credentials(credentials())
        .base_url("https://openapi.koreainvestment.com:9443")
        .token_in_memory()
        .assemble(clock());
    let live_to_paper = Kis::builder()
        .live()
        .credentials(credentials())
        .base_url("https://openapivts.koreainvestment.com:29443")
        .token_in_memory()
        .assemble(clock());

    for result in [paper_to_live.map(|_| ()), live_to_paper.map(|_| ())] {
        assert_eq!(result.unwrap_err().kind(), ErrorKind::Configuration);
    }
}

// ---- build() ----

#[tokio::test]
async fn kis_client_20_build_returns_after_getting_a_token() {
    let server = FakeServer::start().await;
    server.script([issued()]);

    let kis = paper(&server).token_in_memory().build().await.unwrap();

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].target, "/oauth2/tokenP");
    assert_eq!(token_of(&kis).await, TOKEN);
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn kis_client_21_build_reports_why_it_got_no_token() {
    let cases = [
        (Reply::json(403, BAD_SECRET), ErrorKind::Auth),
        (Reply::json(403, ISSUE_LIMITED), ErrorKind::RateLimited),
        (Reply::Close, ErrorKind::Transport),
    ];

    for (reply, kind) in cases {
        let server = FakeServer::start().await;
        server.script([reply]);

        let error = paper(&server).token_in_memory().build().await.unwrap_err();

        assert_eq!(error.kind(), kind, "{error}");
        assert_no_secrets(&format!("{error} {error:?}"));
    }
}

#[tokio::test]
async fn kis_client_22_a_second_client_for_the_same_key_does_not_issue_again() {
    let server = FakeServer::start().await;
    server.script([issued()]);
    let credentials = credentials();
    let build = || {
        Kis::builder()
            .credentials(credentials.clone())
            .base_url(server.url())
            .token_in_memory()
            .build()
    };

    let first = build().await.unwrap();
    let second = build().await.unwrap();

    assert_eq!(server.requests().len(), 1);
    assert!(!Arc::ptr_eq(&first.inner, &second.inner));
    assert_eq!(token_of(&second).await, TOKEN);
}

#[tokio::test]
async fn kis_auth_58_the_same_key_with_another_secret_is_refused() {
    let server = FakeServer::start().await;
    server.script([issued()]);
    let credentials = credentials();
    let _first = Kis::builder()
        .credentials(credentials.clone())
        .base_url(server.url())
        .token_in_memory()
        .build()
        .await
        .unwrap();
    let keys = credentials.into_keys();
    let other: Credentials<_> = Credentials::checked(keys.app_key(), "another-secret").unwrap();

    let error = Kis::builder()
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
async fn kis_client_6_clients_that_may_order_send_mutations_once() {
    let server = FakeServer::start().await;
    server.script([issued(), ok()]);
    let kis = paper(&server)
        .rate_limiter(RateLimiter::unlimited())
        .token_in_memory()
        .build()
        .await
        .unwrap();
    let request = Request::post(
        "/uapi/domestic-stock/v1/trading/order-cash",
        "VTTC0802U",
        &serde_json::json!({"PDNO": "005930"}),
    )
    .unwrap();

    let response = kis.mutate::<serde_json::Value>(request).await.unwrap();

    assert_eq!(response.value["output"]["n"], 1);
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].method, "POST");
}

#[tokio::test]
async fn kis_client_22_a_different_key_or_address_issues_its_own_token() {
    let server = FakeServer::start().await;
    let other = FakeServer::start().await;
    server.script([issued(), issued()]);
    other.script([issued()]);
    let credentials = credentials();

    let _one = paper(&server).token_in_memory().build().await.unwrap();
    let _two = paper(&server).token_in_memory().build().await.unwrap();
    let _same_key_here = Kis::builder()
        .credentials(credentials.clone())
        .base_url(other.url())
        .token_in_memory()
        .build()
        .await
        .unwrap();

    assert_eq!(server.requests().len(), 2);
    assert_eq!(other.requests().len(), 1);
}

#[tokio::test]
async fn kis_client_23_only_a_live_trading_client_is_warned_about() {
    let server = FakeServer::start().await;
    server.script([issued(), issued(), issued()]);
    let (log, _guard) = capture_log();
    // Use the default live call interval, but point the address at the fake server.
    let live = || Kis::builder().live();

    paper(&server).token_in_memory().build().await.unwrap();
    live()
        .credentials(credentials())
        .base_url(server.url())
        .token_in_memory()
        .build()
        .await
        .unwrap();
    assert!(!log.text().contains("WARN"), "{}", log.text());

    live()
        .allow_live_orders()
        .credentials(credentials())
        .base_url(server.url())
        .token_in_memory()
        .build()
        .await
        .unwrap();
    let text = log.text();
    assert!(
        text.contains("WARN") && text.contains("allowed to place live orders"),
        "{text}"
    );
    assert_no_secrets(&text);
}

#[test]
fn kis_client_24_build_outside_a_runtime_is_a_configuration_error() {
    let builder = Kis::builder().credentials(credentials()).token_in_memory();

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
async fn kis_client_30_clones_share_the_client() {
    let server = FakeServer::start().await;
    server.script([issued()]);
    let kis = paper(&server).token_in_memory().build().await.unwrap();

    let clone = kis.clone();

    assert!(Arc::ptr_eq(&kis.inner, &clone.inner));
}

#[tokio::test]
async fn kis_client_31_dropping_every_clone_releases_the_shared_state() {
    let server = FakeServer::start().await;
    server.script([issued()]);
    let credentials = credentials();
    let build = || {
        Kis::builder()
            .credentials(credentials.clone())
            .base_url(server.url())
            .token_in_memory()
            .build()
    };

    let kis = build().await.unwrap();
    let clone = kis.clone();
    drop(kis);
    drop(clone);
    // The token in memory is gone with the state, so the next client has to issue one. The
    // issuance interval belongs to the key and is still in force (TRANSPORT-AUTH-59).
    let error = build().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::RateLimited);
    assert_eq!(server.requests().len(), 1);
}

#[test]
fn kis_client_32_the_client_and_build_are_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    fn assert_send<T: Send>(_: &T) {}

    assert_send_sync::<Kis<Paper>>();
    assert_send_sync::<Kis<LiveReadOnly>>();
    assert_send_sync::<Kis<LiveTrading>>();
    assert_send_sync::<KisBuilder<Paper, HasCredentials, HasTokenStore>>();
    let builder = Kis::builder().credentials(credentials()).token_in_memory();
    assert_send(&builder.build());
}
