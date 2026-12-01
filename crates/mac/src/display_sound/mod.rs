//! macOS adapters for Display & Sound. AppKit operations run on the main thread.

mod audio;
mod display_hardware;
mod displays;
mod keys;
mod workspace;

pub use audio::{AudioChanges, CoreAudio};
pub use display_hardware::{MacDisplayHardware, MacDisplays, online_external_displays};
pub use displays::screens;
pub use keys::{
    KeyTap, ReplayKey, TapEvent, TapMode, accessibility, function_keys_adjust_brightness,
    open_accessibility_settings, replay_key,
};
pub use workspace::{MusicEvent, WorkspaceEvent, WorkspaceEvents, WorkspaceMusic, uptime};
