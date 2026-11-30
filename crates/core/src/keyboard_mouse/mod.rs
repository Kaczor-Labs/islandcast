//! Input rules and persistent preferences for Keyboard & Mouse.

mod keyboard;
mod settings;
#[cfg(feature = "storage")]
mod store;
mod trackpad;

pub use keyboard::{Action, App, Decision, Input, Keyboard, Layout, Modifiers, System};
pub use settings::{Feature, QuitMode, Settings, Switch};
#[cfg(feature = "storage")]
pub use store::{Store, StoreError};
pub use trackpad::{Button, ButtonDecision, ButtonRoute, Contact, Trackpad, TrackpadFrame};
