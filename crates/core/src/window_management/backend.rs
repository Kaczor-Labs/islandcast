// Ported to Rust on 2026-12-01 from Tinycast (AGPL-3.0-or-later).
// Tinycast/Features/WindowManagement/Service/WindowMover.swift @ 9d19a6e507efb49ab1796a47711ecf0f8acae6dc

use std::fmt::Debug;

use crate::Rect;

use super::{Screen, SpaceDirection};

/// The observed window geometry and capabilities from a single invocation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowState {
    pub frame: Rect,
    pub can_move: bool,
    pub fullscreen: Option<bool>,
}

/// Whether the native fullscreen exit request succeeded, failed ambiguously, or was unavailable.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExitFullscreen {
    Accepted,
    Unconfirmed,
    Unavailable,
}

/// Platform operations used to place the last-used window.
pub trait WindowBackend {
    type Window: Debug + PartialEq;
    type Focus;
    type ResizeGuard;

    /// Resolves current or remembered focus, requesting Accessibility only for an external target.
    fn target(&mut self, focus: Option<&Self::Focus>) -> Option<Self::Window>;

    /// Refreshes the displays and the coordinate conversion used by subsequent frame operations.
    fn screens(&mut self) -> Vec<Screen>;

    /// Reads the frame, position writability and fullscreen state.
    fn state(&mut self, window: &Self::Window) -> Option<WindowState>;

    /// Reads size writability before a placement that changes size.
    fn can_resize(&mut self, window: &Self::Window) -> bool;

    /// Reads the current frame without repeating capability queries.
    fn frame(&mut self, window: &Self::Window) -> Option<Rect>;

    /// Reads only the fullscreen state, with a reduced platform messaging timeout.
    fn fullscreen_during_transition(&mut self, window: &Self::Window) -> Option<bool>;

    /// Reads only the fullscreen state at the normal timeout, for a command that starts from it
    /// (Tinycast/Features/WindowManagement/Service/WindowMover.swift:34-38, 195).
    fn fullscreen(&mut self, window: &Self::Window) -> Option<bool> {
        self.fullscreen_during_transition(window)
    }

    /// Requests native fullscreen exit once.
    fn exit_fullscreen(&mut self, window: &Self::Window) -> ExitFullscreen;

    /// Requests native fullscreen entry when the target supports it.
    fn enter_fullscreen(&mut self, _window: &Self::Window) -> ExitFullscreen {
        ExitFullscreen::Unavailable
    }

    /// Switches the current Space without selecting a target window.
    fn switch_space(&mut self, _direction: SpaceDirection) -> bool {
        false
    }

    /// Temporarily suppresses enhanced Accessibility behavior during writes when appropriate.
    fn prepare_resize(&mut self, window: &Self::Window) -> Self::ResizeGuard;

    /// Writes a frame atomically when the native window offers that operation.
    fn set_frame(&mut self, _window: &Self::Window, _frame: Rect) -> Option<bool> {
        None
    }

    /// Writes a position in global Y-down points.
    fn set_position(&mut self, window: &Self::Window, x: f64, y: f64) -> bool;

    /// Writes the requested size in points.
    fn set_size(&mut self, window: &Self::Window, width: f64, height: f64);
}
