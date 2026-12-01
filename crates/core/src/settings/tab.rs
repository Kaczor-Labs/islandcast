// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Settings/SettingsTab.swift. AGPL-3.0-or-later.
//
// Changed in the port: only the pages Islandcast has are kept.

//! The Settings pages and the sidebar sections that group them.

use crate::IconTint;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    General,
    Applications,
    SystemActions,
    About,
    KeyboardMouse,
    DisplaySound,
    Emoji,
    WindowManagement,
    Capture,
}

impl Tab {
    pub const ALL: [Self; 9] = [
        Self::General,
        Self::Applications,
        Self::SystemActions,
        Self::WindowManagement,
        Self::About,
        Self::KeyboardMouse,
        Self::DisplaySound,
        Self::Emoji,
        Self::Capture,
    ];

    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tab| tab.slug() == slug)
    }

    /// Spelled out, so renaming a case never breaks a saved link.
    pub fn slug(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Applications => "applications",
            Self::SystemActions => "system-actions",
            Self::About => "about",
            Self::KeyboardMouse => "keyboard-mouse",
            Self::DisplaySound => "display-sound",
            Self::Emoji => "emoji",
            Self::WindowManagement => "window-management",
            Self::Capture => "capture",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Applications => "Applications",
            Self::SystemActions => "System Actions",
            Self::About => "About",
            Self::KeyboardMouse => "Keyboard & Mouse",
            Self::DisplaySound => "Display & Sound",
            Self::Emoji => "Emoji & Symbols",
            Self::WindowManagement => "Window Management",
            Self::Capture => "Capture",
        }
    }

    pub fn system_image(self) -> &'static str {
        match self {
            Self::General => "switch.2",
            Self::Applications => "square.grid.2x2.fill",
            Self::SystemActions => "bolt.fill",
            Self::About => "info.circle.fill",
            Self::KeyboardMouse => "keyboard",
            Self::DisplaySound => "speaker.wave.2",
            Self::Emoji => "face.smiling.inverse",
            Self::WindowManagement => "macwindow",
            Self::Capture => "camera.viewfinder",
        }
    }

    pub fn tint(self) -> IconTint {
        match self {
            Self::General | Self::About => IconTint::Gray,
            Self::Applications => IconTint::Cyan,
            Self::SystemActions => IconTint::Orange,
            Self::KeyboardMouse => IconTint::Graphite,
            Self::DisplaySound => IconTint::Gray,
            Self::Emoji => IconTint::Orange,
            Self::WindowManagement => IconTint::Cyan,
            Self::Capture => IconTint::Blue,
        }
    }
}

/// Declaration order is display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    General,
    Launcher,
    Advanced,
    Features,
}

impl Section {
    pub const ALL: [Self; 4] = [
        Self::General,
        Self::Launcher,
        Self::Advanced,
        Self::Features,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Launcher => "Launcher",
            Self::Advanced => "Advanced",
            Self::Features => "Features",
        }
    }

    pub fn tabs(self) -> &'static [Tab] {
        match self {
            Self::General => &[Tab::General],
            Self::Launcher => &[Tab::Applications, Tab::SystemActions],
            Self::Advanced => &[Tab::About],
            Self::Features => &[
                Tab::KeyboardMouse,
                Tab::DisplaySound,
                Tab::Emoji,
                Tab::WindowManagement,
                Tab::Capture,
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_sits_in_exactly_one_section_and_reads_back_from_its_slug() {
        let listed: Vec<Tab> = Section::ALL
            .iter()
            .flat_map(|section| section.tabs().iter().copied())
            .collect();
        assert_eq!(listed, Tab::ALL);
        for tab in Tab::ALL {
            assert_eq!(Tab::from_slug(tab.slug()), Some(tab));
            assert!(!tab.title().is_empty() && !tab.system_image().is_empty());
        }
        assert_eq!(Tab::from_slug("backup"), None);
    }
}
