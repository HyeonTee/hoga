//! The official endpoint (TOSS-HTTP-1). The rest of the HTTP settings are shared
//! (`hoga_transport::http`).

use hoga_core::Result;
use hoga_transport::http::BaseUrl;

/// Toss Securities has one server. Both modes use it.
const BASE_URL: &str = "https://openapi.tossinvest.com";

/// The official endpoint (TOSS-HTTP-1).
pub(crate) fn official() -> Result<BaseUrl> {
    BaseUrl::parse(BASE_URL)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toss_http_1_the_official_address_is_one() {
        let url = official().unwrap();

        assert_eq!(
            url.join("/api/v1/prices", &[]).as_str(),
            "https://openapi.tossinvest.com/api/v1/prices"
        );
    }
}
