use std::path::PathBuf;

use super::{ColorFormat, RecordingSettings};

/// Capture features with master switches.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Feature {
    /// Still screenshots, OCR and the manual editor.
    Screenshots,
    /// Screen video and trimming.
    Recording,
    /// System eyedropper and recent colors.
    ColorPicker,
}

impl Feature {
    /// Master switches in Settings order.
    pub const ALL: [Self; 3] = [Self::Screenshots, Self::Recording, Self::ColorPicker];

    /// Label used for a master switch.
    pub fn title(self) -> &'static str {
        match self {
            Self::Screenshots => "Screenshots",
            Self::Recording => "Screen Recording",
            Self::ColorPicker => "Color Picker",
        }
    }
}

/// The built-in capture commands, in Settings order.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Command {
    /// Freeze displays for a selection.
    Area,
    /// Capture the display beneath the pointer.
    Screen,
    /// Open the original of the latest still.
    Edit,
    /// Freeze displays and recognize text in the selection.
    Text,
    /// Record a selected area.
    RecordArea,
    /// Record a selected window.
    RecordWindow,
    /// Record the screen at the pointer.
    RecordScreen,
    /// Start the system eyedropper.
    PickColor,
}

impl Command {
    /// Built-in commands in their display order.
    pub const ALL: [Self; 8] = [
        Self::Area,
        Self::Screen,
        Self::Edit,
        Self::Text,
        Self::RecordArea,
        Self::RecordWindow,
        Self::RecordScreen,
        Self::PickColor,
    ];

    /// Stable storage and dispatch identifier.
    pub fn id(self) -> &'static str {
        match self {
            Self::Area => "command:nc-screenshot-area",
            Self::Screen => "command:nc-screenshot-display",
            Self::Edit => "command:nc-edit-last-screenshot",
            Self::Text => "command:nc-capture-text",
            Self::RecordArea => "command:nc-record-area",
            Self::RecordWindow => "command:nc-record-window",
            Self::RecordScreen => "command:nc-record-screen",
            Self::PickColor => "command:nc-pick-color",
        }
    }

    /// Key for use by a shared global shortcut dispatcher.
    pub fn hotkey_id(self) -> String {
        format!("hotkey.{}", self.id())
    }

    /// Command label used in Settings, search and notices.
    pub fn title(self) -> &'static str {
        match self {
            Self::Area => "Capture Area",
            Self::Screen => "Capture Screen",
            Self::Edit => "Edit Last Screenshot",
            Self::Text => "Capture Text",
            Self::RecordArea => "Record Area",
            Self::RecordWindow => "Record Window",
            Self::RecordScreen => "Record Screen",
            Self::PickColor => "Pick Color",
        }
    }

    /// Search terms supplied alongside the title and user alias.
    pub fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::Area
            | Self::Screen
            | Self::RecordArea
            | Self::RecordWindow
            | Self::RecordScreen => &[],
            Self::Edit => &["annotate", "markup", "capture editor"],
            Self::Text => &["ocr", "copy text", "recognize"],
            Self::PickColor => &["eyedropper", "hex", "rgb", "hsl", "sample"],
        }
    }

    /// Master switch that owns this command.
    pub fn feature(self) -> Feature {
        match self {
            Self::PickColor => Feature::ColorPicker,
            Self::RecordArea | Self::RecordWindow | Self::RecordScreen => Feature::Recording,
            _ => Feature::Screenshots,
        }
    }
}

/// A physical key and modifier bitmask from the shared shortcut recorder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Hotkey {
    /// Platform key code, or none for a modifier-only shortcut.
    pub key_code: Option<u16>,
    /// Modifier flags in the shared recorder's representation.
    pub modifiers: u32,
}

/// Launcher and shortcut overrides for one built-in command.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandSettings {
    /// Optional alias, preserving nonblank input as typed.
    pub alias: Option<String>,
    /// Optional global shortcut.
    pub hotkey: Option<Hotkey>,
    /// Include in launcher search when its master switch is enabled.
    pub shown: bool,
}

impl Default for CommandSettings {
    fn default() -> Self {
        Self {
            alias: None,
            hotkey: None,
            shown: true,
        }
    }
}

/// Where still captures go immediately after selection.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Destination {
    /// Replace the pasteboard with a PNG.
    #[default]
    Clipboard,
    /// Save a PNG in the screenshot folder.
    File,
    /// Save first, then try the pasteboard.
    Both,
}

/// The capture-wide settings loaded from the app's capture store.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Preferences {
    /// Enable screenshots, OCR and the editor.
    pub screenshots: bool,
    /// Enable the eyedropper and its Settings actions.
    pub color_picker: bool,
    /// Screen video options.
    pub recording: RecordingSettings,
    /// Output for completed still captures.
    pub destination: Destination,
    /// Open a new still in the editor before writing output.
    pub edit_after_capture: bool,
    /// User-selected directory. Downloads is used when absent.
    pub screenshot_folder: Option<PathBuf>,
    /// Allow app windows designated as shareable in stills and shared screens.
    pub show_own_windows: bool,
    /// Text format for picked and recent colors.
    pub color_format: ColorFormat,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            screenshots: true,
            color_picker: false,
            recording: RecordingSettings::default(),
            destination: Destination::Clipboard,
            edit_after_capture: false,
            screenshot_folder: None,
            show_own_windows: true,
            color_format: ColorFormat::Hex,
        }
    }
}

impl Preferences {
    /// Whether a master switch is on.
    pub fn enabled(&self, feature: Feature) -> bool {
        match feature {
            Feature::Screenshots => self.screenshots,
            Feature::Recording => self.recording.enabled,
            Feature::ColorPicker => self.color_picker,
        }
    }
}
