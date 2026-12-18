pub(crate) mod auth;
pub(crate) mod rss;
pub(crate) mod youtube;

#[derive(Debug)]
pub(crate) enum FeedError {
    OAuthListener,
    BrowserOpen,
    SignInCancelled,
    SignInTimeout,
    SignInStateMismatch,
    SignInRejected { message: Option<String> },
    TokenCache,
    SubscriptionsShape,
    SubscriptionsInvalid,
    SubscriptionsMissingItems,
    SubscriptionInvalidChannelId,
    SubscriptionMissingChannelId,
    SubscriptionsPageToken,
    MetadataCancelled,
    Io(std::io::Error),
    Request(reqwest::Error),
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
