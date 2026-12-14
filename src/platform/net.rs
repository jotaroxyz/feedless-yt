use reqwest::{blocking::Client, redirect::Policy};
use std::time::Duration;

#[derive(Clone, Copy)]
pub(crate) enum HttpPreset {
    OAuthToken,
    OAuthRevoke,
    DataApi,
    Feed,
    Images,
}

pub(crate) fn http_client(preset: HttpPreset) -> reqwest::Result<Client> {
    let (timeout, connect, redirect) = match preset {
        HttpPreset::OAuthToken => (20, None, None),
        HttpPreset::OAuthRevoke => (15, None, None),
        HttpPreset::DataApi => (20, Some(5), None),
        HttpPreset::Feed => (15, Some(5), Some(https_redirects("feed"))),
        HttpPreset::Images => (10, Some(5), Some(https_redirects("image"))),
    };
    let mut builder = Client::builder().timeout(Duration::from_secs(timeout));
    if let Some(seconds) = connect {
        builder = builder.connect_timeout(Duration::from_secs(seconds));
    }
    if let Some(policy) = redirect {
        builder = builder.redirect(policy);
    }
    builder.build()
}

fn https_redirects(noun: &'static str) -> Policy {
    Policy::custom(move |attempt| {
        if attempt.url().scheme() != "https" {
            attempt.error(format!("{noun} redirects must use HTTPS"))
        } else if attempt.previous().len() >= 5 {
            attempt.error(format!("too many {noun} redirects"))
        } else {
            attempt.follow()
        }
    })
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
