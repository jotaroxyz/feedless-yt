use reqwest::{blocking::Client, redirect::Policy};
use std::time::Duration;

/// Blocking HTTP client presets. each variant preserves the timeout,
/// connect-timeout, and redirect policy of the call site it replaces;
/// presets must not be harmonized without reviewing every site.
#[derive(Clone, Copy)]
pub(crate) enum HttpPreset {
    OAuthToken,
    OAuthRevoke,
    /// OAuth-authenticated YouTube Data API calls (profile, subscriptions);
    /// default redirects.
    DataApi,
    Feed,
    Images,
}

pub(crate) fn http_client(preset: HttpPreset) -> reqwest::Result<Client> {
    match preset {
        HttpPreset::OAuthToken => Client::builder().timeout(Duration::from_secs(20)).build(),
        HttpPreset::OAuthRevoke => Client::builder().timeout(Duration::from_secs(15)).build(),
        HttpPreset::DataApi => Client::builder()
            .timeout(Duration::from_secs(20))
            .connect_timeout(Duration::from_secs(5))
            .build(),
        HttpPreset::Feed => Client::builder()
            .timeout(Duration::from_secs(15))
            .connect_timeout(Duration::from_secs(5))
            .redirect(Policy::custom(|attempt| {
                if attempt.url().scheme() != "https" {
                    attempt.error("feed redirects must use HTTPS")
                } else if attempt.previous().len() >= 5 {
                    attempt.error("too many feed redirects")
                } else {
                    attempt.follow()
                }
            }))
            .build(),
        HttpPreset::Images => Client::builder()
            .timeout(Duration::from_secs(10))
            .connect_timeout(Duration::from_secs(10))
            .redirect(Policy::custom(|attempt| {
                if attempt.url().scheme() != "https" {
                    attempt.error("image redirects must use HTTPS")
                } else if attempt.previous().len() > 10 {
                    attempt.error("too many image redirects")
                } else {
                    attempt.follow()
                }
            }))
            .build(),
    }
}

#[cfg(test)]
mod tests {
    use super::{http_client, HttpPreset};

    #[test]
    fn every_preset_builds() {
        for preset in [
            HttpPreset::OAuthToken,
            HttpPreset::OAuthRevoke,
            HttpPreset::DataApi,
            HttpPreset::Feed,
            HttpPreset::Images,
        ] {
            assert!(http_client(preset).is_ok());
        }
    }
}
