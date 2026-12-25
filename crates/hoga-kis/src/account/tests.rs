//! Tests for the account handle. `kis_account_N` in a test name refers to `KIS-ACCOUNT-N` in
//! the spec. The account numbers are made up.

use hoga_core::{AccountId, ErrorKind, LiveReadOnly, LiveTrading, Mode, Paper};

use crate::client::tests::{issued, paper};
use crate::http::test_server::FakeServer;
use crate::{Kis, KisAccount};

const NUMBER: &str = "50123456";
const ACCOUNT: &str = "50123456-01";

async fn client(server: &FakeServer) -> Kis<Paper> {
    server.script([issued()]);
    paper(server).token_in_memory().build().await.unwrap()
}

#[test]
fn kis_account_1_every_mode_can_bind_an_account() {
    fn check<M: Mode>(kis: &Kis<M>, id: AccountId) {
        let _: hoga_core::Result<KisAccount<M>> = kis.account(id);
    }

    // Compiling is passing. All three modes have the method.
    let _ = check::<Paper>;
    let _ = check::<LiveReadOnly>;
    let _ = check::<LiveTrading>;
}

#[tokio::test]
async fn kis_account_2_an_account_that_is_not_ten_digits_is_rejected() {
    let server = FakeServer::start().await;
    let kis = client(&server).await;

    for text in ["50123456", "501234560", "50123456-012", "5012-3456-0123"] {
        let error = kis.account(AccountId::new(text).unwrap()).unwrap_err();

        assert_eq!(error.kind(), ErrorKind::InvalidRequest, "{text}");
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains(NUMBER), "{shown}");
        assert!(shown.contains("product code"), "{shown}");
    }
}

#[tokio::test]
async fn kis_account_3_binding_an_account_sends_nothing() {
    let server = FakeServer::start().await;
    let kis = client(&server).await;
    let before = server.requests().len();

    let account = kis.account(AccountId::new(ACCOUNT).unwrap()).unwrap();

    assert_eq!(account.id().expose(), "5012345601");
    assert_eq!(server.requests().len(), before);
}

#[tokio::test]
async fn kis_account_4_a_handle_shares_the_client_and_can_be_cloned_and_sent() {
    fn sendable<T: Clone + Send + Sync + 'static>(_: &T) {}

    let server = FakeServer::start().await;
    let kis = client(&server).await;

    let account = kis.account(AccountId::new(ACCOUNT).unwrap()).unwrap();
    let copy = account.clone();

    sendable(&account);
    assert_eq!(copy.id(), account.id());
    // No second token was asked for: the handle uses the client it came from.
    let _: &Kis<Paper> = account.client();
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn kis_account_5_debug_output_hides_all_but_the_end_of_the_account_number() {
    let server = FakeServer::start().await;
    let kis = client(&server).await;
    let account = kis.account(AccountId::new(ACCOUNT).unwrap()).unwrap();

    let shown = format!("{account:?} {account:#?}");

    assert!(shown.contains("****5601"), "{shown}");
    assert!(shown.contains("Paper"), "{shown}");
    assert!(!shown.contains(NUMBER), "{shown}");
}
