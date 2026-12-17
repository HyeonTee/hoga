//! 모의투자 서버에 붙어 토큰을 얻는다.
//!
//! 실행하기 전에 `HOGA_KIS_PAPER_APP_KEY`와 `HOGA_KIS_PAPER_APP_SECRET`을 환경 변수로
//! 설정한다. hoga는 `.env` 파일을 읽지 않는다. 토큰은 첫 번째 인자로 준 디렉터리(없으면
//! `.hoga`)에 저장되며, 다시 실행하면 저장된 토큰을 써서 발급 요청을 보내지 않는다.
//!
//! ```text
//! cargo run -p hoga-kis --example paper_connect
//! ```

use hoga_kis::Kis;

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kis::Result<()> {
    let cache_dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| ".hoga".to_owned());

    let kis = Kis::builder()
        .credentials_from_env()?
        .token_cache_dir(cache_dir)?
        .build()
        .await?;

    // Debug 출력에는 앱 키, 시크릿, 토큰이 나타나지 않는다.
    println!("{kis:#?}");
    Ok(())
}
