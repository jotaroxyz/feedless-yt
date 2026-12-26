use crate::platform::logging;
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

impl HttpPreset {
    fn label(self) -> &'static str {
        match self {
            Self::OAuthToken => "oauth_token",
            Self::OAuthRevoke => "oauth_revoke",
            Self::DataApi => "data_api",
            Self::Feed => "feed",
            Self::Images => "images",
        }
    }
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
    builder.build().inspect_err(|error| {
        logging::warn(format!(
            "network client failed preset={} {}",
            preset.label(),
            error_detail(error)
        ));
    })
}

pub(crate) fn error_detail(error: &reqwest::Error) -> String {
    let kind = if error.is_timeout() {
        "timeout"
    } else if error.is_connect() {
        "connect"
    } else if error.is_redirect() {
        "redirect"
    } else if error.is_decode() {
        "decode"
    } else if error.is_body() {
        "body"
    } else if error.is_builder() {
        "builder"
    } else if error.is_status() {
        "status"
    } else {
        "request"
    };
    let mut fields = format!("kind={kind}");
    if let Some(status) = error.status() {
        fields.push_str(&format!(" status={}", status.as_u16()));
    }
    let mut causes: Vec<String> = Vec::new();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        let text = logging::sanitize_untrusted(&cause.to_string(), 160);
        if !text.is_empty() && !causes.contains(&text) {
            causes.push(text);
        }
        source = cause.source();
    }
    if !causes.is_empty() {
        fields.push_str(&format!(" cause={}", causes.join(" <- ").replace(' ', "_")));
    }
    fields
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
