//! The official endpoints (KIWOOM-HTTP-1). The rest of the HTTP settings are shared
//! (`hoga_transport::http`).

use hoga_core::Result;
use hoga_transport::http::BaseUrl;

use crate::environment::Site;

const PAPER_BASE_URL: &str = "https://mockapi.kiwoom.com";
const LIVE_BASE_URL: &str = "https://api.kiwoom.com";

/// The official endpoint of an environment (KIWOOM-HTTP-1).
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
    fn kiwoom_http_1_each_environment_has_its_official_address() {
        let paper = official(Site::Paper).unwrap();
        let live = official(Site::Live).unwrap();

        assert!(is_official(&paper, Site::Paper));
        assert!(!is_official(&paper, Site::Live));
        assert!(is_official(
            &BaseUrl::parse(LIVE_BASE_URL).unwrap(),
            Site::Live
        ));
        assert!(!is_official(
            &BaseUrl::parse("https://api.kiwoom.com:9443").unwrap(),
            Site::Live
        ));

        assert_eq!(
            paper.join("/x", &[]).as_str(),
            "https://mockapi.kiwoom.com/x"
        );
        assert_eq!(live.join("/x", &[]).as_str(), "https://api.kiwoom.com/x");
    }
}
