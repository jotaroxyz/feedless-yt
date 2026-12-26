use crate::feed::FeedError;

pub(crate) fn feed(error: &FeedError) -> String {
    match error {
        FeedError::OAuthListener => "Could not open a local OAuth callback".into(),
        #[cfg(not(windows))]
        FeedError::BrowserOpen => "Could not open the system browser".into(),
        FeedError::SignInCancelled => "Google sign-in cancelled".into(),
        FeedError::SignInTimeout => "Google sign-in timed out".into(),
        FeedError::SignInStateMismatch => "Google sign-in state did not match".into(),
        FeedError::SignInRejected { message } => message
            .clone()
            .unwrap_or_else(|| "Google sign-in was cancelled".into()),
        FeedError::TokenCache => "OAuth token cache is unavailable".into(),
        FeedError::SubscriptionsShape => "Expected an object in subscriptions response".into(),
        FeedError::SubscriptionsInvalid => "Invalid subscriptions response".into(),
        FeedError::SubscriptionsMissingItems => "Subscriptions response is missing items".into(),
        FeedError::SubscriptionInvalidChannelId => "Subscription has an invalid channel ID".into(),
        FeedError::SubscriptionMissingChannelId => "Subscription is missing a channel ID".into(),
        FeedError::SubscriptionsPageToken => "Invalid or repeated subscriptions page token".into(),
        FeedError::MetadataCancelled => "Metadata operation cancelled".into(),
        FeedError::Io => {
            "Cannot complete Google sign-in on this device; retry sign-in".into()
        }
        FeedError::Request => {
            "Google request failed; check the connection and the OAuth client configuration, then retry"
                .into()
        }
        FeedError::Url => {
            "Cannot prepare Google sign-in; update the application and retry".into()
        }
    }
}
