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
    open_accessibility_settings, post_transport_key, replay_key,
};
pub use workspace::{MusicEvent, WorkspaceEvent, WorkspaceEvents, WorkspaceMusic, uptime};

impl crate::Panel {
    /// Gives a passive level report the resting pill's material.
    pub fn adopt_level(window: &impl raw_window_handle::HasWindowHandle) -> Option<Self> {
        let panel = Self::adopt_pill(window)?;
        panel.window.setIgnoresMouseEvents(true);
        Some(panel)
    }
}
