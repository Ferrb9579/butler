//! Alerts on the phone: what the app listens to while it is put away.
//!
//! An Android service of this app keeps one quiet connection to each server.
//! It runs in the same process as the window, which can be gone meanwhile, so
//! nothing here belongs to the window's thread.

mod desk;
#[cfg_attr(target_os = "android", path = "android.rs")]
#[cfg_attr(not(target_os = "android"), path = "elsewhere.rs")]
pub mod system;
mod watch;

pub use desk::{Place, Wishes};
pub use watch::{
    Link, about, allowed, links, look_at, on_change, open_app, servers_changed, wish, wishes,
};
