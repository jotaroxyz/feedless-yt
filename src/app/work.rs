use super::Event;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, Sender},
    Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ActiveJob {
    Login,
    Subscriptions,
    Feed,
    Logout,
}

#[derive(Debug, Default)]
pub(crate) struct CancelToken {
    flag: Arc<AtomicBool>,
}

impl CancelToken {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn shared(&self) -> Arc<AtomicBool> {
        self.flag.clone()
    }

    pub(super) fn shares(&self, flag: &Arc<AtomicBool>) -> bool {
        Arc::ptr_eq(&self.flag, flag)
    }

    #[cfg(windows)]
    pub(super) fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }

    pub(super) fn cancel(&self) {
        self.flag.store(true, Ordering::Release);
    }
}

impl Drop for CancelToken {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[derive(Debug)]
pub(crate) struct Job<T> {
    pub(super) cancel: CancelToken,
    pub(super) result: Option<Receiver<T>>,
}

impl<T> Job<T> {
    pub(super) fn new(cancel: CancelToken, result: Receiver<T>) -> Self {
        Self {
            cancel,
            result: Some(result),
        }
    }

    pub(super) fn take_reply(&mut self, disconnected: impl FnOnce() -> T) -> Option<T> {
        let reply = match self.result.as_ref()?.try_recv() {
            Ok(reply) => reply,
            Err(mpsc::TryRecvError::Disconnected) => disconnected(),
            Err(mpsc::TryRecvError::Empty) => return None,
        };
        self.result = None;
        Some(reply)
    }

    #[cfg(windows)]
    pub(super) fn finish(
        slot: &mut Option<Self>,
        disconnected: impl FnOnce() -> T,
    ) -> Option<(T, bool)> {
        let mut job = slot.take()?;
        let Some(reply) = job.take_reply(disconnected) else {
            *slot = Some(job);
            return None;
        };
        Some((reply, job.cancel.is_cancelled()))
    }
}

#[derive(Default)]
pub(crate) struct Work {
    pub(super) active: Option<ActiveJob>,
    pub(super) login_url: Option<String>,
    pub(super) events: Option<Receiver<Event>>,
    pub(super) sender: Option<Sender<Event>>,
    pub(super) feed: Option<CancelToken>,
    pub(super) feed_refresh: bool,
}

impl Work {
    pub(super) fn busy(&self) -> bool {
        self.active.is_some()
    }

    pub(super) fn sender(&mut self) -> Sender<Event> {
        if let Some(sender) = &self.sender {
            return sender.clone();
        }
        let (tx, rx) = mpsc::channel();
        self.events = Some(rx);
        self.sender = Some(tx.clone());
        tx
    }

    pub(super) fn begin(&mut self, job: ActiveJob) -> Sender<Event> {
        let tx = self.sender();
        self.active = Some(job);
        self.login_url = None;
        tx
    }

    pub(super) fn begin_profile(&mut self) -> Sender<Event> {
        self.sender()
    }

    pub(super) fn begin_feed(&mut self, cancel: CancelToken) -> Sender<Event> {
        let tx = self.sender();
        self.feed = Some(cancel);
        self.active = Some(ActiveJob::Feed);
        self.login_url = None;
        tx
    }

    pub(super) fn end(&mut self) {
        self.active = None;
        self.login_url = None;
    }

    pub(super) fn clear_feed_refresh(&mut self) {
        self.feed_refresh = false;
    }

    pub(super) fn finish(&mut self, job: ActiveJob) {
        if self.active == Some(job) {
            self.active = None;
        }
    }

    pub(super) fn cancel_feed(&mut self) {
        self.feed = None;
        self.finish(ActiveJob::Feed);
    }

    pub(super) fn owns_feed(&self, owner: &Arc<AtomicBool>) -> bool {
        self.feed
            .as_ref()
            .is_some_and(|current| current.shares(owner))
            && !owner.load(Ordering::Relaxed)
    }

    pub(super) fn drain(&mut self) -> Vec<Event> {
        self.events
            .as_ref()
            .map(|events| events.try_iter().collect())
            .unwrap_or_default()
    }

    pub(super) fn demand_feed_refresh(&mut self) {
        self.feed_refresh = true;
    }

    pub(super) fn demand_feed_refresh_if(&mut self, job: ActiveJob) {
        self.feed_refresh |= self.active == Some(job);
    }

    pub(super) fn take_feed_refresh(&mut self) -> bool {
        std::mem::take(&mut self.feed_refresh)
    }
}
