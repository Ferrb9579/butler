//! The window for working on the app shows no alerts of its own.

use super::desk::{Card, Place};
use std::time::Duration;

pub fn show(_: &Card) {}
pub fn clear(_: Place) {}
pub fn run(_: bool) {}
pub fn say(_: &str) {}
pub fn stay_awake(_: Duration) {}
pub fn log(words: &str) {
    eprintln!("{words}");
}
pub fn ask_to_alert() {}
pub fn ask_to_run_freely() {}
pub fn open_settings() {}
