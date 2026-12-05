#![deny(clippy::undocumented_unsafe_blocks)]

pub mod ai_usage_model;
pub mod clipboard_store;
pub mod emoji_store;
pub mod ics;
pub mod island;
pub mod launcher_model;
pub mod settings_store;
pub mod sources;
pub mod style_tokens;
pub mod timer_alarm;

#[cfg(all(target_os = "linux", feature = "gtk"))]
pub mod app;
#[cfg(all(target_os = "linux", feature = "gtk"))]
pub mod dbus;
#[cfg(all(target_os = "linux", feature = "gtk"))]
pub mod pages;
#[cfg(all(target_os = "linux", feature = "gtk"))]
pub mod style;
