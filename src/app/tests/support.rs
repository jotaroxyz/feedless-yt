use crate::app::{Event, FeedlessApp, PlaybackState, Screen, Services};
use crate::data::model::{Subscription, Video};
use crate::feed::auth::{OAuthClient, Session};
use chrono::{DateTime, Utc};
use eframe::egui;
use std::{
    path::PathBuf,
    sync::{mpsc, Arc},
};

pub(super) fn synthetic_path(name: &str) -> PathBuf {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock")
        .as_nanos();
    std::env::temp_dir().join(format!(
        "feedless-yt-{name}-{}-{timestamp}.json",
        std::process::id()
    ))
}

/// native playback state showing `video`, with no resolved media yet.
pub(super) fn playing_state(video: Video) -> PlaybackState {
    let mut state = PlaybackState::default();
    state.video = Some(video);
    state
}

pub(super) fn synthetic_video(title: &str) -> Video {
    Video {
        video_id: "Abc_-012345".into(),
        channel_id: "channel-a".into(),
        title: title.into(),
        channel_title: "Example channel".into(),
        published_at: DateTime::parse_from_rfc3339("2024-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc),
        thumbnail_url: None,
        duration: None,
        view_count: None,
    }
}

pub(super) fn settings_app(count: usize) -> FeedlessApp {
    let mut app = FeedlessApp {
        screen: Screen::Feed,
        subscriptions: (0..count)
            .map(|index| Subscription {
                channel_id: format!("channel-{index}"),
                title: format!("Channel {index}"),
                description: "description must not be drawn".into(),
                thumbnail_url: None,
            })
            .collect(),
        selected_channels: (0..count)
            .filter(|index| index % 2 == 0)
            .map(|index| format!("channel-{index}"))
            .collect(),
        ..Default::default()
    };
    app.open_settings(&egui::Context::default());
    app
}

pub(super) fn synthetic_subscription_failure(
    _: OAuthClient,
    _: Session,
    tx: mpsc::Sender<Event>,
    _: egui::Context,
) {
    tx.send(Event::Subscriptions(Err("synthetic import failure".into())))
        .unwrap();
}

pub(super) fn synthetic_login_failure(_: OAuthClient, tx: mpsc::Sender<Event>) {
    tx.send(Event::LoggedIn(Err("synthetic login failure".into())))
        .unwrap();
}

/// account workers faked to fail; every other service stays real.
pub(super) fn synthetic_services() -> Services {
    Services {
        subscription_worker: Some(Arc::new(synthetic_subscription_failure)),
        login_worker: Some(Arc::new(synthetic_login_failure)),
        #[cfg(windows)]
        cookie_checker: None,
        #[cfg(windows)]
        cookie_refresher: None,
    }
}
