use super::{spawn_worker, text, CancelToken, FeedlessApp, Job};
use crate::platform::{
    logging,
    updater::{self, Release, StagedUpdate},
};
use eframe::egui;
use std::sync::mpsc;

#[derive(Default)]
pub(super) enum UpdatePhase {
    #[default]
    Idle,
    Checking(Job<Result<Option<Release>, String>>),
    Prompt(Release),
    Downloading {
        release: Release,
        job: Job<Result<StagedUpdate, String>>,
    },
    Failed {
        release: Release,
        message: String,
    },
}

impl UpdatePhase {
    pub(super) fn has_prompt(&self) -> bool {
        matches!(
            self,
            Self::Prompt(_) | Self::Downloading { .. } | Self::Failed { .. }
        )
    }

    fn dismiss(&mut self) {
        if matches!(self, Self::Prompt(_) | Self::Failed { .. }) {
            *self = Self::Idle;
        }
    }
}

impl FeedlessApp {
    pub(super) fn start_update_check(&mut self, ctx: &egui::Context) {
        let (tx, result) = mpsc::channel();
        spawn_worker(ctx, move || {
            let outcome = updater::check().map_err(|error| error.to_string());
            let _ = tx.send(outcome);
        });
        self.updater = UpdatePhase::Checking(Job::new(CancelToken::new(), result));
    }

    pub(super) fn poll_updater(&mut self, ctx: &egui::Context) {
        match std::mem::take(&mut self.updater) {
            UpdatePhase::Checking(mut job) => {
                match job.take_reply(|| Err("update check worker stopped".into())) {
                    Some(result) => self.finish_update_check(result),
                    None => self.updater = UpdatePhase::Checking(job),
                }
            }
            UpdatePhase::Downloading { release, mut job } => {
                match job.take_reply(|| Err("update download worker stopped".into())) {
                    Some(result) => self.finish_update_download(release, result, ctx),
                    None => self.updater = UpdatePhase::Downloading { release, job },
                }
            }
            other => self.updater = other,
        }
    }

    fn finish_update_check(&mut self, result: Result<Option<Release>, String>) {
        match result {
            Ok(Some(release)) => self.updater = UpdatePhase::Prompt(release),
            Ok(None) => self.updater = UpdatePhase::Idle,
            Err(error) => {
                logging::warn(format!(
                    "updater check failed error={}",
                    logging::sanitize_untrusted(&error, 160)
                ));
                self.updater = UpdatePhase::Idle;
            }
        }
    }

    fn finish_update_download(
        &mut self,
        release: Release,
        result: Result<StagedUpdate, String>,
        ctx: &egui::Context,
    ) {
        let staged = match result {
            Ok(staged) => staged,
            Err(error) => {
                self.update_failed(release, "download", &error);
                return;
            }
        };
        match staged.launch() {
            Ok(()) => {
                self.updater = UpdatePhase::Idle;
                logging::info("updater handoff started");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(error) => {
                let detail = error.to_string();
                self.update_failed(release, "launch", &detail);
            }
        }
    }

    fn update_failed(&mut self, release: Release, stage: &str, error: &str) {
        logging::warn(format!(
            "updater {stage} failed error={}",
            logging::sanitize_untrusted(error, 160)
        ));
        self.updater = UpdatePhase::Failed {
            release,
            message: text::update(error),
        };
    }

    fn start_update_download(&mut self, release: Release, ctx: &egui::Context) {
        let cancel = CancelToken::new();
        let flag = cancel.shared();
        let (tx, result) = mpsc::channel();
        let worker_release = release.clone();
        spawn_worker(ctx, move || {
            let outcome =
                updater::download(&worker_release, &flag).map_err(|error| error.to_string());
            let _ = tx.send(outcome);
        });
        self.updater = UpdatePhase::Downloading {
            release,
            job: Job::new(cancel, result),
        };
    }

    pub(super) fn download_update(&mut self, ctx: &egui::Context) {
        let release = match std::mem::take(&mut self.updater) {
            UpdatePhase::Prompt(release) | UpdatePhase::Failed { release, .. } => release,
            other => {
                self.updater = other;
                return;
            }
        };
        self.start_update_download(release, ctx);
    }

    pub(super) fn cancel_update_download(&mut self) {
        let (release, job) = match std::mem::take(&mut self.updater) {
            UpdatePhase::Downloading { release, job } => (release, job),
            other => {
                self.updater = other;
                return;
            }
        };
        job.cancel.cancel();
        self.updater = UpdatePhase::Prompt(release);
    }

    pub(super) fn dismiss_update(&mut self) {
        self.updater.dismiss();
    }

    pub(super) fn activate_update_prompt(&mut self, ctx: &egui::Context) {
        if !self.profile_open || !self.update_prompt_visible() {
            return;
        }
        self.profile_open = false;
        self.profile_popup_rect = None;
        ctx.memory_mut(|memory| memory.close_popup());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::updater::test_release;
    use std::sync::atomic::Ordering;

    #[test]
    fn incomplete_and_disconnected_checks_never_prompt() {
        let ctx = egui::Context::default();
        let mut app = FeedlessApp::default();
        app.finish_update_check(Err("synthetic check failure".into()));
        assert!(!app.updater.has_prompt());
        assert!(!app.modal_visible());
        assert!(app.error.is_none());
        app.finish_update_check(Ok(None));
        assert!(!app.updater.has_prompt());
        assert!(!app.modal_visible());
        let (tx, rx) = mpsc::channel();
        app.updater = UpdatePhase::Checking(Job::new(CancelToken::new(), rx));
        drop(tx);
        app.poll_updater(&ctx);
        assert!(!app.updater.has_prompt());
        assert!(!app.modal_visible());
        assert!(app.error.is_none());
    }

    #[test]
    fn found_release_cancels_download_and_dismisses() {
        let mut app = FeedlessApp::default();
        let release = test_release("1.4.0");
        app.finish_update_check(Ok(Some(release.clone())));
        assert!(matches!(app.updater, UpdatePhase::Prompt(_)));
        assert!(app.updater.has_prompt());
        assert!(app.modal_visible());
        let cancel = CancelToken::new();
        let flag = cancel.shared();
        let (_, rx) = mpsc::channel();
        app.updater = UpdatePhase::Downloading {
            release,
            job: Job::new(cancel, rx),
        };
        app.cancel_update_download();
        assert!(flag.load(Ordering::Acquire));
        assert!(matches!(app.updater, UpdatePhase::Prompt(_)));
        assert!(app.modal_visible());
        app.dismiss_update();
        assert!(matches!(app.updater, UpdatePhase::Idle));
        assert!(!app.modal_visible());
    }

    #[test]
    fn download_failure_uses_copy_and_dismisses() {
        let mut app = FeedlessApp::default();
        app.finish_update_download(
            test_release("1.4.0"),
            Err("the update download failed".into()),
            &egui::Context::default(),
        );
        match &app.updater {
            UpdatePhase::Failed { message, .. } => {
                assert_eq!(message, "The update download failed");
            }
            _ => panic!("expected a failed update"),
        }
        assert!(app.modal_visible());
        app.dismiss_update();
        assert!(matches!(app.updater, UpdatePhase::Idle));
        assert!(!app.modal_visible());
    }

    #[test]
    fn activation_closes_only_the_profile_popup() {
        let ctx = egui::Context::default();
        let mut app = FeedlessApp {
            updater: UpdatePhase::Prompt(test_release("1.4.0")),
            ..Default::default()
        };
        let other = egui::Id::new("other_popup");
        ctx.memory_mut(|memory| memory.open_popup(other));
        app.activate_update_prompt(&ctx);
        assert!(ctx.memory(|memory| memory.is_popup_open(other)));
        app.profile_open = true;
        app.profile_popup_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(10.0, 10.0),
        ));
        let profile = egui::Id::new("synthetic_profile_popup");
        ctx.memory_mut(|memory| memory.open_popup(profile));
        app.activate_update_prompt(&ctx);
        assert!(!app.profile_open);
        assert!(app.profile_popup_rect.is_none());
        assert!(!ctx.memory(|memory| memory.is_popup_open(profile)));
    }
}
