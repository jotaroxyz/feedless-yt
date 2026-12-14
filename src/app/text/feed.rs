use crate::feed::FeedError;

pub(crate) fn feed(error: &FeedError) -> String {
    match error {
        FeedError::OAuthListener => "could not open a local OAuth callback".into(),
        FeedError::BrowserOpen => "could not open the system browser".into(),
        FeedError::SignInTimeout => "Google sign-in timed out".into(),
        FeedError::SignInStateMismatch => "Google sign-in state did not match".into(),
        FeedError::SignInRejected { message } => message
            .clone()
            .unwrap_or_else(|| "Google sign-in was cancelled".into()),
        FeedError::TokenCache => "OAuth token cache is unavailable".into(),
        FeedError::SubscriptionsShape => "expected an object in subscriptions response".into(),
        FeedError::SubscriptionsInvalid => "invalid subscriptions response".into(),
        FeedError::SubscriptionsMissingItems => "subscriptions response is missing items".into(),
        FeedError::SubscriptionInvalidChannelId => "subscription has an invalid channel ID".into(),
        FeedError::SubscriptionMissingChannelId => "subscription is missing a channel ID".into(),
        FeedError::SubscriptionsPageToken => "invalid or repeated subscriptions page token".into(),
        FeedError::MetadataCancelled => "metadata operation cancelled".into(),
        FeedError::Io(error) => error.to_string(),
        FeedError::Request(error) => error.to_string(),
        FeedError::Url(error) => error.to_string(),
    }
}
