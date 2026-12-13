//! Discord Rich Presence: activity presentation, local-IPC wire, and the
//! off-thread latest-wins publisher.
//!
//! the glob re-export keeps `platform::presence::<item>` paths stable.

mod activity;
mod ipc;
mod worker;

pub(crate) use activity::*;
pub(crate) use worker::Handle;
