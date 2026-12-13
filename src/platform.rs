//! host platform: framing, logging, HTTP presets, private directories, subprocesses, storage,
//! app-id validation, and the Discord presence IPC worker.

pub(crate) mod app_id;
pub(crate) mod framing;
pub(crate) mod logging;
pub(crate) mod net;
pub(crate) mod presence;
pub(crate) mod private;
pub(crate) mod process;
pub(crate) mod storage;
