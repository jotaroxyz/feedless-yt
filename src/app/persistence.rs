use crate::data::model::LocalState;
use crate::platform::storage::{save_json, StorageError};
use std::{
    path::PathBuf,
    sync::{
        mpsc::{self, Receiver, Sender},
        Arc, Condvar, Mutex,
    },
    thread::{self, JoinHandle},
};

#[derive(Default)]
pub(super) struct Persistence {
    inner: Option<Inner>,
}

struct Inner {
    shared: Arc<Shared>,
    errors: Receiver<StorageError>,
    error_tx: Sender<StorageError>,
    worker: Option<JoinHandle<()>>,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

struct State {
    pending: Option<(PathBuf, LocalState)>,
    busy: bool,
    stop: bool,
}

impl Persistence {
    pub(super) fn save(&mut self, path: PathBuf, state: LocalState) {
        let inner = self.inner.get_or_insert_with(Inner::start);
        if inner.worker.is_none() {
            if let Err(error) = save_json(&path, &state) {
                let _ = inner.error_tx.send(error);
            }
            return;
        }
        let mut shared = inner
            .shared
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        shared.pending = Some((path, state));
        inner.shared.wake.notify_one();
    }

    pub(super) fn error(&self) -> Option<StorageError> {
        self.inner.as_ref()?.errors.try_recv().ok()
    }

    pub(super) fn quiesce(&self) {
        let Some(inner) = &self.inner else {
            return;
        };
        let mut shared = inner
            .shared
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        while shared.pending.is_some() || shared.busy {
            shared = inner
                .shared
                .wake
                .wait(shared)
                .unwrap_or_else(|poison| poison.into_inner());
        }
    }
}

impl Drop for Persistence {
    fn drop(&mut self) {
        let Some(inner) = &mut self.inner else {
            return;
        };
        let Some(worker) = inner.worker.take() else {
            return;
        };
        {
            let mut shared = inner
                .shared
                .state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            shared.stop = true;
            inner.shared.wake.notify_all();
        }
        let _ = worker.join();
    }
}

impl Inner {
    fn start() -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                pending: None,
                busy: false,
                stop: false,
            }),
            wake: Condvar::new(),
        });
        let (error_tx, errors) = mpsc::channel();
        let worker = {
            let shared = shared.clone();
            let errors = error_tx.clone();
            thread::Builder::new()
                .name("persistence".into())
                .spawn(move || run(&shared, &errors))
                .ok()
        };
        Self {
            shared,
            errors,
            error_tx,
            worker,
        }
    }
}

fn run(shared: &Shared, errors: &Sender<StorageError>) {
    loop {
        let (path, state) = {
            let mut slot = shared
                .state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            while slot.pending.is_none() && !slot.stop {
                slot = shared
                    .wake
                    .wait(slot)
                    .unwrap_or_else(|poison| poison.into_inner());
            }
            let Some(pending) = slot.pending.take() else {
                return;
            };
            slot.busy = true;
            pending
        };
        let result = save_json(&path, &state);
        let stop = {
            let mut slot = shared
                .state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            slot.busy = false;
            shared.wake.notify_all();
            slot.stop && slot.pending.is_none()
        };
        if let Err(error) = result {
            let _ = errors.send(error);
        }
        if stop {
            return;
        }
    }
}
