pub(crate) mod auth;
pub(crate) mod rss;
pub(crate) mod youtube;

#[derive(Debug)]
pub(crate) enum FeedError {
    OAuthListener,
    #[cfg(not(windows))]
    BrowserOpen,
    SignInCancelled,
    SignInTimeout,
    SignInStateMismatch,
    SignInRejected {
        message: Option<String>,
    },
    TokenCache,
    SubscriptionsShape,
    SubscriptionsInvalid,
    SubscriptionsMissingItems,
    SubscriptionInvalidChannelId,
    SubscriptionMissingChannelId,
    SubscriptionsPageToken,
    MetadataCancelled,
    Io,
    Request,
    Url,
}
