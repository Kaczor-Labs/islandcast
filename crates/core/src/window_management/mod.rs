//! Window Management settings, shortcuts and placement in global points with Y growing downward.

mod backend;
#[cfg(feature = "storage")]
mod geometry;
mod model;
#[cfg(feature = "storage")]
mod runtime;
mod screen;
mod shortcut;
mod space;
#[cfg(feature = "storage")]
mod store;

pub use backend::{ExitFullscreen, WindowBackend, WindowState};
pub use model::{
    ActionId, Anchor, BuiltIn, CommandGroup, CustomSize, Dimension, DimensionUnit, Offset,
    OneOffSize, ParseSizeIdError, Settings, SizeDraft, SizeId, SizeSpec, WindowLink,
};
#[cfg(feature = "storage")]
pub use runtime::{Invocation, LinkConsent, LinkError, RunOutcome, Wakeup, WindowRunner};
pub use screen::{Screen, appkit_to_global, display_top, host_screen};
pub use shortcut::{
    CaptureKey, Chord, HeldModifiers, ModifierKey, ModifierTaps, Modifiers, Shortcut, TapCount,
    TapEvent, TapMode, capture_key,
};
#[cfg(feature = "storage")]
pub use store::{Action, StoreError, WindowStore};

pub use space::{SpaceDirection, SpaceField, SpacePhase, augment_space_event, space_fields};
