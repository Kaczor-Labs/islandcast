//! Window Management settings, shortcuts and placement in global points with Y growing downward.

mod geometry;
mod model;
mod runtime;
mod shortcut;
mod store;

pub use geometry::{Screen, appkit_to_global, display_top, host_screen};
pub use model::{
    ActionId, Anchor, BuiltIn, CommandGroup, CustomSize, Dimension, DimensionUnit, Offset,
    OneOffSize, ParseSizeIdError, Settings, SizeDraft, SizeId, SizeSpec, WindowLink,
};
pub use runtime::{
    ExitFullscreen, Invocation, LinkConsent, LinkError, RunOutcome, Wakeup, WindowBackend,
    WindowRunner, WindowState,
};
pub use shortcut::{
    CaptureKey, Chord, HeldModifiers, ModifierKey, ModifierTaps, Modifiers, Shortcut, TapCount,
    TapEvent, TapMode, capture_key,
};
pub use store::{Action, StoreError, WindowStore};
