//! Tests for the symbol list. `kis_symbol_N` in a test name refers to `KIS-SYMBOL-N` in the
//! spec.
//!
//! The rows have the layout of the files downloaded on 2026-12-22: the first 63 bytes as
//! measured, the rest filled in to the measured row length.

use std::num::NonZeroU32;
use std::time::Duration;

use hoga_core::{LiveReadOnly, Paper, RateLimit, RateLimiter, RetryPolicy};

use super::*;
use crate::client::tests::{issued, live, paper};
use crate::http::test_server::{FakeServer, Reply};

const KOSPI_WIDTH: usize = 288;
const KOSDAQ_WIDTH: usize = 282;
const KONEX_WIDTH: usize = 245;

fn cp949(text: &str) -> Vec<u8> {
    encoding_rs::EUC_KR.encode(text).0.into_owned()
}

/// One row: code (9), standard code (12), name (40), group code (2), then filler.
fn row(code: &str, isin: &str, name: &str, group: &str, width: usize) -> Vec<u8> {
    let mut row = format!("{code:<9}{isin}").into_bytes();
    let mut name = cp949(name);
    name.resize(40, b' ');
    row.extend(name);
    row.extend(group.as_bytes());
    row.resize(width, b'0');
    row.push(b'\n');
    row
}

fn file(rows: &[Vec<u8>]) -> Vec<u8> {
    rows.concat()
}

/// A zip archive with one file, deflated as KIS sends it.
fn zip(name: &str, contents: &[u8]) -> Vec<u8> {
    let packed = miniz_oxide::deflate::compress_to_vec(contents, 6);
    zip_with(name, contents, &packed, 8, 0)
}

fn zip_with(name: &str, contents: &[u8], data: &[u8], method: u16, flags: u16) -> Vec<u8> {
    let crc = archive::crc32(contents);
    let len = |bytes: &[u8]| u32::try_from(bytes.len()).unwrap();
    let name_len = u16::try_from(name.len()).unwrap();
    let mut fields = Vec::new();
    fields.extend(20_u16.to_le_bytes()); // version needed
    fields.extend(flags.to_le_bytes());
    fields.extend(method.to_le_bytes());
    fields.extend([0; 4]); // time and date
    fields.extend(crc.to_le_bytes());
    fields.extend(len(data).to_le_bytes());
    fields.extend(len(contents).to_le_bytes());
    fields.extend(name_len.to_le_bytes());
    fields.extend(0_u16.to_le_bytes()); // extra field length

    let mut archive = vec![0x50, 0x4b, 0x03, 0x04];
    archive.extend(&fields);
    archive.extend(name.as_bytes());
    archive.extend(data);
    let directory = len(&archive);
    archive.extend([0x50, 0x4b, 0x01, 0x02]);
    archive.extend(20_u16.to_le_bytes()); // version made by
    archive.extend(&fields);
    archive.extend([0; 12]); // comment length, disk, attributes
    archive.extend(0_u32.to_le_bytes()); // offset of the local header
    archive.extend(name.as_bytes());
    let directory_len = len(&archive) - directory;
    archive.extend([0x50, 0x4b, 0x05, 0x06]);
    archive.extend([0; 4]); // disk numbers
    archive.extend(1_u16.to_le_bytes());
    archive.extend(1_u16.to_le_bytes());
    archive.extend(directory_len.to_le_bytes());
    archive.extend(directory.to_le_bytes());
    archive.extend(0_u16.to_le_bytes()); // comment length
    archive
}

fn reply(archive: Vec<u8>) -> Reply {
    Reply::Respond {
        status: 200,
        headers: vec![("content-type", "application/zip".to_owned())],
        body: archive,
    }
}

fn kospi() -> Vec<u8> {
    file(&[
        row("005930", "KR7005930003", "삼성전자", "ST", KOSPI_WIDTH),
        row("069500", "KR7069500007", "KODEX 200", "EF", KOSPI_WIDTH),
        row(
            "Q500067",
            "KRG500000675",
            "신한 레버리지 ETN",
            "EN",
            KOSPI_WIDTH,
        ),
        row(
            "F70100034",
            "KR5701000345",
            "한투한미넥스트혁신성장1(A)",
            "BC",
            KOSPI_WIDTH,
        ),
        row(
            "0106J0",
            "KR70106J0006",
            "대신 KOSPI200인덱스 X클래스",
            "PF",
            KOSPI_WIDTH,
        ),
    ])
}

fn kosdaq() -> Vec<u8> {
    file(&[
        row("000250", "KR7000250001", "삼천당제약", "ST", KOSDAQ_WIDTH),
        row("900110", "HK0000057197", "딥커머스", "FS", KOSDAQ_WIDTH),
    ])
}

fn konex() -> Vec<u8> {
    file(&[row(
        "0061P0",
        "KR70061P0001",
        "에이치스틸",
        "ST",
        KONEX_WIDTH,
    )])
}

fn nxt_kospi() -> Vec<u8> {
    file(&[row("005930", "KR7005930003", "삼성전자", "ST", KOSPI_WIDTH)])
}

fn nxt_kosdaq() -> Vec<u8> {
    file(&[row(
        "000250",
        "KR7000250001",
        "삼천당제약",
        "ST",
        KOSDAQ_WIDTH,
    )])
}

/// The five replies of a complete download, in the order hoga asks.
fn all_files() -> Vec<Reply> {
    vec![
        reply(zip("kospi_code.mst", &kospi())),
        reply(zip("kosdaq_code.mst", &kosdaq())),
        reply(zip("konex_code.mst", &konex())),
        reply(zip("nxt_kospi_code.mst", &nxt_kospi())),
        reply(zip("nxt_kosdaq_code.mst", &nxt_kosdaq())),
    ]
}

async fn client(server: &FakeServer) -> Kis<Paper> {
    client_with(server, RetryPolicy::none()).await
}

async fn client_with(server: &FakeServer, retry: RetryPolicy) -> Kis<Paper> {
    server.script([issued()]);
    paper(server)
        .token_in_memory()
        .rate_limiter(RateLimiter::unlimited())
        .retry(retry)
        .build()
        .await
        .unwrap()
}

async fn symbols(server: &FakeServer, kis: &Kis<Paper>) -> Result<Vec<ListedSymbol>> {
    kis.symbols_from(&BaseUrl::parse(&server.url()).unwrap())
        .await
}

/// The error of a download whose first file is the given archive.
async fn error_for(archive: Vec<u8>) -> Error {
    let server = FakeServer::start().await;
    let kis = client(&server).await;
    server.script([reply(archive)]);
    symbols(&server, &kis).await.unwrap_err()
}

#[tokio::test]
async fn kis_symbol_1_every_mode_can_list_symbols() {
    let server = FakeServer::start().await;
    server.script([issued()]);
    let kis: Kis<LiveReadOnly> = live(&server).token_in_memory().build().await.unwrap();
    server.script(all_files());

    let listed = kis
        .symbols_from(&BaseUrl::parse(&server.url()).unwrap())
        .await
        .unwrap();

    assert_eq!(listed.len(), 8);
}

#[test]
fn kis_symbol_2_the_files_come_from_the_official_address_over_https() {
    let base = BaseUrl::parse(OFFICIAL_URL).unwrap();

    let url = base.join("/common/master/kospi_code.mst.zip", &[]);

    assert_eq!(
        url.as_str(),
        "https://new.real.download.dws.co.kr/common/master/kospi_code.mst.zip"
    );
}

#[tokio::test]
async fn kis_symbol_2_five_files_are_asked_for_one_after_another() {
    let server = FakeServer::start().await;
    let kis = client(&server).await;
    server.script(all_files());

    symbols(&server, &kis).await.unwrap();

    let requests = server.requests();
    let targets: Vec<&str> = requests
        .iter()
        .skip(1)
        .map(|request| request.target.as_str())
        .collect();
    assert_eq!(
        targets,
        [
            "/common/master/kospi_code.mst.zip",
            "/common/master/kosdaq_code.mst.zip",
            "/common/master/konex_code.mst.zip",
            "/common/master/nxt_kospi_code.mst.zip",
            "/common/master/nxt_kosdaq_code.mst.zip",
        ]
    );
    assert!(
        requests
            .iter()
            .skip(1)
            .all(|request| request.method == "GET")
    );
}

#[tokio::test]
async fn kis_symbol_3_a_download_carries_no_key_and_no_token() {
    let server = FakeServer::start().await;
    let limiter = RateLimiter::isolated(RateLimit::per_second(NonZeroU32::new(1).unwrap()));
    server.script([issued()]);
    let kis = paper(&server)
        .token_in_memory()
        .rate_limiter(limiter)
        .build()
        .await
        .unwrap();
    server.script(all_files());
    let started = std::time::Instant::now();

    kis.symbols_from(&BaseUrl::parse(&server.url()).unwrap())
        .await
        .unwrap();

    for request in server.requests().iter().skip(1) {
        for name in ["appkey", "appsecret", "authorization", "tr_id", "custtype"] {
            assert!(request.header(name).is_none(), "{name} was sent");
        }
    }
    // Five requests at one a second would take four seconds through the rate limiter.
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[tokio::test]
async fn kis_symbol_4_a_server_error_is_retried_and_other_statuses_are_not() {
    let server = FakeServer::start().await;
    let retry = RetryPolicy::default()
        .with_max_attempts(NonZeroU32::new(2).unwrap())
        .with_base_delay(Duration::from_millis(1));
    let kis = client_with(&server, retry).await;
    let mut replies = vec![Reply::json(503, "busy")];
    replies.extend(all_files());
    server.script(replies);

    assert_eq!(symbols(&server, &kis).await.unwrap().len(), 8);

    server.script([Reply::json(503, "busy"), Reply::json(503, "busy")]);
    let error = symbols(&server, &kis).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Transport);
    assert_eq!(error.http_status(), Some(503));

    let before = server.requests().len();
    server.script([Reply::json(404, "gone")]);
    let error = symbols(&server, &kis).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other);
    assert_eq!(error.http_status(), Some(404));
    assert_eq!(server.requests().len(), before + 1);
}

#[tokio::test]
async fn kis_symbol_5_an_archive_or_a_file_that_is_too_large_is_refused() {
    let error = error_for(vec![0; MAX_ARCHIVE_BYTES + 1]).await;
    assert_eq!(error.kind(), ErrorKind::Decode);

    // Small on the wire, huge once unpacked.
    let huge = vec![b'0'; MAX_FILE_BYTES + 1];
    let archive = zip("kospi_code.mst", &huge);
    assert!(archive.len() < MAX_ARCHIVE_BYTES);
    assert_eq!(
        archive::unpack(&archive, MAX_FILE_BYTES),
        Err("the file in the archive is too large")
    );

    // An archive that lies about the size does not get to unpack past what it declared.
    let contents = vec![b'0'; 1024];
    let packed = miniz_oxide::deflate::compress_to_vec(&vec![b'0'; 1024 * 1024], 6);
    let lying = zip_with("kospi_code.mst", &contents, &packed, 8, 0);
    assert_eq!(
        archive::unpack(&lying, MAX_FILE_BYTES),
        Err("the archive is damaged")
    );
}

#[test]
fn kis_symbol_6_a_stored_or_deflated_single_file_is_unpacked() {
    let contents = kospi();

    let deflated = archive::unpack(&zip("kospi_code.mst", &contents), MAX_FILE_BYTES);
    let stored = archive::unpack(
        &zip_with("kospi_code.mst", &contents, &contents, 0, 0),
        MAX_FILE_BYTES,
    );

    assert_eq!(deflated.as_deref(), Ok(&contents[..]));
    assert_eq!(stored.as_deref(), Ok(&contents[..]));
    // The value every implementation of this checksum agrees on.
    assert_eq!(archive::crc32(b"123456789"), 0xCBF4_3926);
}

#[test]
fn kis_symbol_6_anything_else_is_refused_without_panicking() {
    let contents = kospi();
    let good = zip("kospi_code.mst", &contents);
    let unpack = |archive: &[u8]| archive::unpack(archive, MAX_FILE_BYTES);

    assert_eq!(unpack(b""), Err("it is not a zip archive"));
    assert_eq!(
        unpack(b"<html>not found</html>"),
        Err("it is not a zip archive")
    );
    assert_eq!(
        unpack(&zip_with("a", &contents, &contents, 0, 1)),
        Err("the file in the archive is encrypted")
    );
    assert_eq!(
        unpack(&zip_with("a", &contents, &contents, 12, 0)),
        Err("the file in the archive uses an unsupported compression method")
    );

    let mut two = good.clone();
    let count = two.len() - 12;
    two[count] = 2;
    assert_eq!(
        unpack(&two),
        Err("the archive does not hold exactly one file")
    );

    // A flipped byte in the data fails the checksum or the decoder.
    let mut flipped = good.clone();
    let data = 30 + "kospi_code.mst".len();
    flipped[data + 5] ^= 0xFF;
    assert_eq!(unpack(&flipped), Err("the archive is damaged"));

    // Whatever is cut off or overwritten, the result is an error, never a panic.
    for end in 0..good.len() {
        assert!(unpack(&good[..end]).is_err(), "cut at {end}");
    }
    for at in 0..good.len() {
        let mut broken = good.clone();
        broken[at] = 0xFF;
        let _ = unpack(&broken);
    }
}

#[tokio::test]
async fn kis_symbol_7_the_start_of_each_row_is_read() {
    let server = FakeServer::start().await;
    let kis = client(&server).await;
    server.script(all_files());

    let listed = symbols(&server, &kis).await.unwrap();

    let samsung = &listed[0];
    assert_eq!(samsung.symbol, Symbol::kr("005930").unwrap());
    assert_eq!(samsung.name, "삼성전자");
    assert_eq!(samsung.isin.as_deref(), Some("KR7005930003"));
    assert_eq!(samsung.listed_on, None);
    assert_eq!(samsung.shares, None);
    assert_eq!(samsung.base_price, None);
    assert_eq!(samsung.state, None);
    // Codes longer than six characters, and names that fill most of the field.
    assert_eq!(listed[2].symbol, Symbol::kr("Q500067").unwrap());
    assert_eq!(listed[3].symbol, Symbol::kr("F70100034").unwrap());
    assert_eq!(listed[3].name, "한투한미넥스트혁신성장1(A)");
    assert_eq!(listed[1].name, "KODEX 200");
}

#[tokio::test]
async fn kis_symbol_7_a_file_with_carriage_returns_or_no_rows_is_read() {
    let server = FakeServer::start().await;
    let kis = client(&server).await;
    let with_cr: Vec<u8> = konex()
        .into_iter()
        .flat_map(|byte| {
            if byte == b'\n' {
                vec![b'\r', b'\n']
            } else {
                vec![byte]
            }
        })
        .collect();
    let mut replies = all_files();
    replies[2] = reply(zip("konex_code.mst", &with_cr));
    replies[4] = reply(zip("nxt_kosdaq_code.mst", b""));
    server.script(replies);

    let listed = symbols(&server, &kis).await.unwrap();

    assert_eq!(listed.len(), 8);
    assert_eq!(listed[7].name, "에이치스틸");
    assert!(!listed[5].nxt);
}

#[tokio::test]
async fn kis_symbol_8_the_kind_follows_the_group_code() {
    let server = FakeServer::start().await;
    let kis = client(&server).await;
    server.script(all_files());

    let listed = symbols(&server, &kis).await.unwrap();

    let kinds: Vec<SecurityKind> = listed.iter().map(|listed| listed.kind).collect();
    assert_eq!(
        kinds,
        [
            SecurityKind::Stock,
            SecurityKind::Etf,
            SecurityKind::Etn,
            SecurityKind::BeneficiaryCertificate,
            SecurityKind::Other,
            SecurityKind::Stock,
            SecurityKind::ForeignStock,
            SecurityKind::Stock,
        ]
    );
    assert_eq!(kind_of(b"RT"), SecurityKind::Reit);
    assert_eq!(kind_of(b"IF"), SecurityKind::InfrastructureFund);
    assert_eq!(kind_of(b"MF"), SecurityKind::MutualFund);
    assert_eq!(kind_of(b"SW"), SecurityKind::Warrant);
    assert_eq!(kind_of(b"DR"), SecurityKind::DepositaryReceipt);
    assert_eq!(kind_of(b"ZZ"), SecurityKind::Other);
}

#[tokio::test]
async fn kis_symbol_9_rows_come_in_file_order_with_their_listing_and_nxt_flag() {
    let server = FakeServer::start().await;
    let kis = client(&server).await;
    server.script(all_files());

    let listed = symbols(&server, &kis).await.unwrap();

    let summary: Vec<(String, Listing, bool)> = listed
        .iter()
        .map(|listed| (listed.symbol.to_string(), listed.listing, listed.nxt))
        .collect();
    let expected = [
        ("005930", Listing::Kospi, true),
        ("069500", Listing::Kospi, false),
        ("Q500067", Listing::Kospi, false),
        ("F70100034", Listing::Kospi, false),
        ("0106J0", Listing::Kospi, false),
        ("000250", Listing::Kosdaq, true),
        ("900110", Listing::Kosdaq, false),
        ("0061P0", Listing::Konex, false),
    ];
    assert_eq!(summary.len(), expected.len());
    for (got, want) in summary.iter().zip(expected) {
        assert_eq!((got.0.as_str(), got.1, got.2), want);
    }
}

#[tokio::test]
async fn kis_symbol_10_a_file_with_the_wrong_shape_is_a_decode_error() {
    let good = row("005930", "KR7005930003", "삼성전자", "ST", KOSPI_WIDTH);
    let short = row("069500", "KR7069500007", "KODEX 200", "EF", KOSPI_WIDTH - 1);
    let mut bad_name = good.clone();
    bad_name[21] = 0xFF;
    let mut cases = vec![
        ("not an archive", b"<html>".to_vec()),
        (
            "rows of different lengths",
            zip("k", &file(&[good.clone(), short])),
        ),
        ("rows too short", zip("k", b"005930   KR7005930003\n")),
        (
            "lowercase code",
            zip(
                "k",
                &row("abc", "KR7005930003", "삼성전자", "ST", KOSPI_WIDTH),
            ),
        ),
        (
            "bad standard code",
            zip(
                "k",
                &row("005930", "kr7005930003", "삼성전자", "ST", KOSPI_WIDTH),
            ),
        ),
        (
            "empty name",
            zip("k", &row("005930", "KR7005930003", "", "ST", KOSPI_WIDTH)),
        ),
    ];
    cases.push(("name that is not CP949", zip("k", &bad_name)));

    for (case, archive) in cases {
        let error = error_for(archive).await;
        assert_eq!(error.kind(), ErrorKind::Decode, "{case}");
        let text = format!("{error} {error:?}");
        assert!(text.contains("kospi_code"), "{case}: {text}");
        assert!(
            !text.contains("005930") && !text.contains("삼성"),
            "{case}: {text}"
        );
    }
}

#[test]
fn kis_symbol_11_a_listed_symbol_serializes_with_its_field_names() {
    let listed = ListedSymbol::new(
        Symbol::kr("005930").unwrap(),
        "삼성전자".to_owned(),
        Listing::Kospi,
        SecurityKind::InfrastructureFund,
        true,
    )
    .with_isin("KR7005930003".to_owned());

    assert_eq!(
        serde_json::to_value(&listed).unwrap(),
        serde_json::json!({
            "symbol": "KR:005930",
            "name": "삼성전자",
            "listing": "kospi",
            "kind": "infrastructure_fund",
            "nxt": true,
            "isin": "KR7005930003",
            "listed_on": null,
            "shares": null,
            "base_price": null,
            "state": null,
        })
    );
}
