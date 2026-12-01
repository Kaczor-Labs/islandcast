/// A fixed row on the Keyboard & Mouse settings page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(usize)]
pub enum Feature {
    /// Hide the front app with Command-M.
    HideCommandM,
    /// Use the Mission Control key to toggle Show Desktop.
    ShowDesktop,
    /// Require confirmation for Command-Q.
    QuitProtection,
    /// Translate a three-finger tap or press into a middle click.
    TrackpadMiddleClick,
}

impl Feature {
    /// The four settings rows in display order.
    pub const ALL: [Self; 4] = [
        Self::HideCommandM,
        Self::ShowDesktop,
        Self::QuitProtection,
        Self::TrackpadMiddleClick,
    ];
}

/// The user's preference for a behavior, independent of system permissions.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Switch {
    /// Apply the behavior when the platform supports it and access is available.
    #[default]
    On,
    /// Pass the behavior's inputs through unchanged.
    Off,
}

/// How a user confirms Command-Q.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum QuitMode {
    /// Hold Command-Q for 800 milliseconds.
    #[default]
    Hold,
    /// Press and release Q, then press the same key again within one second.
    DoublePress,
}

/// A snapshot of the four independent switches and quit confirmation settings.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Settings {
    switches: [Switch; Feature::ALL.len()],
    quit_mode: QuitMode,
    quit_enabled: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            switches: [Switch::On; Feature::ALL.len()],
            quit_mode: QuitMode::Hold,
            quit_enabled: true,
        }
    }
}

impl Settings {
    /// Returns the saved switch, even when the OS cannot provide the behavior.
    #[must_use]
    pub fn switch(&self, feature: Feature) -> Switch {
        self.switches[feature as usize]
    }

    /// Updates a switch in memory without changing the saved quit mode.
    pub fn set_switch(&mut self, feature: Feature, value: Switch) {
        self.switches[feature as usize] = value;
    }

    /// Returns the selected mode even when Quit Protection is off.
    #[must_use]
    pub fn quit_mode(&self) -> QuitMode {
        self.quit_mode
    }

    /// Sets the confirmation method in memory.
    pub fn set_quit_mode(&mut self, mode: QuitMode) {
        self.quit_mode = mode;
    }

    /// Returns the hidden gate under the Quit Protection switch; off leaves Command-Q alone.
    #[must_use]
    pub fn quit_enabled(&self) -> bool {
        self.quit_enabled
    }

    /// A snapshot with every switch off and the quit settings at their defaults.
    #[must_use]
    pub fn all_off() -> Self {
        Self {
            switches: [Switch::Off; Feature::ALL.len()],
            ..Self::default()
        }
    }

    /// Returns whether Quit Protection is enabled by both its switch and the legacy gate.
    #[must_use]
    pub fn protects_quit(&self) -> bool {
        self.switch(Feature::QuitProtection) == Switch::On && self.quit_enabled
    }

    #[cfg(feature = "storage")]
    pub(super) fn disable_legacy_quit_gate(&mut self) {
        self.quit_enabled = false;
    }
}
