//! account authentication and feed data sources.

pub(crate) mod auth;
pub(crate) mod rss;
pub(crate) mod youtube;

/// Why a feed or account request failed. Identity and structured detail
/// only: the app decides what the user reads.
#[derive(Debug)]
pub(crate) enum FeedError {
    // Chrome-extension-style sign-in flow.
    /// the local OAuth callback listener could not be opened
    OAuthListener,
    /// the system browser could not be opened
    BrowserOpen,
    /// the sign-in page was not completed in time
    SignInTimeout,
    /// the callback state did not match the request
    SignInStateMismatch,
    /// Google returned an error instead of a code
    SignInRejected { message: Option<String> },
    /// the access-token cache is poisoned
    TokenCache,
    // YouTube Data API responses.
    /// a subscriptions page is not a JSON object
    SubscriptionsShape,
    /// a subscriptions page does not deserialize
    SubscriptionsInvalid,
    /// a non-empty account returned no items
    SubscriptionsMissingItems,
    /// an item carries a channel ID outside the accepted grammar
    SubscriptionInvalidChannelId,
    /// an item carries no channel ID at all
    SubscriptionMissingChannelId,
    /// a pagination token was empty or repeated
    SubscriptionsPageToken,
    /// metadata enrichment was cancelled
    MetadataCancelled,
    // technical causes; the app shows their own text.
    /// an io failure
    Io(std::io::Error),
    /// an HTTP failure
    Request(reqwest::Error),
    /// a URL that would not parse
    Url(url::ParseError),
}

impl From<std::io::Error> for FeedError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<reqwest::Error> for FeedError {
    fn from(error: reqwest::Error) -> Self {
        Self::Request(error)
    }
}

impl From<url::ParseError> for FeedError {
    fn from(error: url::ParseError) -> Self {
        Self::Url(error)
    }
}
