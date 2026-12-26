use crate::data::model::{FeedOptions, LocalState, Profile, Subscription, Video, WatchProgress};
use crate::feed::auth::{OAuthClient, Session};
use std::collections::{BTreeMap, HashSet};

#[derive(Default)]
pub(crate) struct Workspace {
    pub(super) client: Option<OAuthClient>,
    pub(super) session: Option<Session>,
    pub(super) profile: Profile,
    pub(super) subscriptions: Vec<Subscription>,
    pub(super) subscriptions_imported: bool,
    pub(super) selected_channels: HashSet<String>,
    pub(super) feed_options: FeedOptions,
    pub(super) videos: Vec<Video>,
    pub(super) watch_history: Vec<Video>,
    pub(super) watch_progress: BTreeMap<String, WatchProgress>,
}

impl Workspace {
    pub(super) fn restore(&mut self, state: LocalState) -> bool {
        self.selected_channels = state.selected_channels.into_iter().collect();
        self.subscriptions_imported = state.subscriptions.is_some();
        self.subscriptions = state.subscriptions.unwrap_or_default();
        self.profile = state.profile.unwrap_or_default();
        self.videos = state.videos;
        self.watch_history = state.watch_history;
        self.watch_progress = state.watch_progress;
        self.watch_progress
            .retain(|video_id, _| self.watch_history.iter().any(|v| &v.video_id == video_id));
        self.subscriptions_imported || !self.selected_channels.is_empty() || !self.videos.is_empty()
    }

    pub(super) fn local_state(&self) -> LocalState {
        let mut selected_channels: Vec<_> = self.selected_channels.iter().cloned().collect();
        selected_channels.sort();
        LocalState {
            selected_channels,
            subscriptions: self
                .subscriptions_imported
                .then(|| self.subscriptions.clone()),
            profile: Some(self.profile.clone()),
            videos: self.videos.clone(),
            watch_history: self.watch_history.clone(),
            watch_progress: self.watch_progress.clone(),
        }
    }

    pub(super) fn reset_account(&mut self) {
        self.session = None;
        self.profile = Profile::default();
        self.subscriptions.clear();
        self.subscriptions_imported = false;
        self.selected_channels.clear();
        self.feed_options = FeedOptions::default();
        self.videos.clear();
        self.watch_history.clear();
        self.watch_progress.clear();
    }

    pub(super) fn prune_selection(&mut self) -> bool {
        let previous = self.selected_channels.len();
        self.selected_channels
            .retain(|id| self.subscriptions.iter().any(|item| &item.channel_id == id));
        self.prune_feed_filter();
        self.selected_channels.len() != previous
    }

    pub(super) fn prune_feed_filter(&mut self) {
        self.feed_options.retain_channels(&self.selected_channels);
    }

    pub(super) fn feed_channels(&self) -> Vec<(String, String)> {
        let mut channels: Vec<_> = self
            .subscriptions
            .iter()
            .filter(|channel| self.selected_channels.contains(&channel.channel_id))
            .map(|channel| (channel.channel_id.clone(), channel.title.clone()))
            .collect();
        let known: HashSet<_> = channels
            .iter()
            .map(|(channel_id, _)| channel_id.as_str())
            .collect();
        let mut extra: Vec<_> = self
            .selected_channels
            .iter()
            .filter(|channel_id| !known.contains(channel_id.as_str()))
            .map(|channel_id| {
                let title = self
                    .videos
                    .iter()
                    .find(|video| &video.channel_id == channel_id)
                    .map(|video| video.channel_title.clone())
                    .unwrap_or_else(|| channel_id.clone());
                (channel_id.clone(), title)
            })
            .collect();
        extra.sort_by(|left, right| left.0.cmp(&right.0));
        channels.extend(extra);
        channels
    }

    pub(super) fn prune_channel_history(&mut self, channel_id: &str) {
        let mut removed = HashSet::new();
        self.watch_history.retain(|video| {
            if video.channel_id == channel_id {
                removed.insert(video.video_id.clone());
                false
            } else {
                true
            }
        });
        self.watch_progress
            .retain(|video_id, _| !removed.contains(video_id));
    }

    pub(super) fn clear_watch_history(&mut self) {
        self.watch_history.clear();
        self.watch_progress.clear();
    }
}
