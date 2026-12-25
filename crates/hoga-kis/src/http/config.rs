//! The official endpoints (KIS-HTTP-1). The rest of the HTTP settings are shared
//! (`hoga_transport::http`).

use hoga_core::Result;
use hoga_transport::http::BaseUrl;

use crate::environment::Site;

const PAPER_BASE_URL: &str = "https://openapivts.koreainvestment.com:29443";
const LIVE_BASE_URL: &str = "https://openapi.koreainvestment.com:9443";

/// The official endpoint of an environment (KIS-HTTP-1).
pub(crate) fn official(site: Site) -> Result<BaseUrl> {
    BaseUrl::parse(match site {
        Site::Paper => PAPER_BASE_URL,
        Site::Live => LIVE_BASE_URL,
    })
}

/// Whether an address is the official server of that environment. The port must match too.
pub(crate) fn is_official(url: &BaseUrl, site: Site) -> bool {
    official(site).is_ok_and(|official| official == *url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kis_http_1_each_environment_has_its_official_address() {
        let paper = official(Site::Paper).unwrap();
        let live = official(Site::Live).unwrap();

        assert!(is_official(&paper, Site::Paper));
        assert!(!is_official(&paper, Site::Live));
        assert!(is_official(
            &BaseUrl::parse(LIVE_BASE_URL).unwrap(),
            Site::Live
        ));
        assert!(!is_official(
            &BaseUrl::parse("https://openapi.koreainvestment.com").unwrap(),
            Site::Live
        ));

        assert_eq!(
            paper.join("/x", &[]).as_str(),
            "https://openapivts.koreainvestment.com:29443/x"
        );
        assert_eq!(
            live.join("/x", &[]).as_str(),
            "https://openapi.koreainvestment.com:9443/x"
        );
    }
}
