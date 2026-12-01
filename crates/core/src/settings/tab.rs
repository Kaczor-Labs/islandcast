// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Settings/SettingsTab.swift. AGPL-3.0-or-later.
//
// Changed in the port: only the pages Islandcast has are kept, so the Features section, which
// would be empty, is left out with them.

//! The Settings pages and the sidebar sections that group them.

use crate::IconTint;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    General,
    Applications,
    SystemActions,
    About,
    Downloads,
    SmallTools,
    ScriptCommands,
    Dictation,
}

impl Tab {
    pub const ALL: [Self; 8] = [
        Self::General,
        Self::Applications,
        Self::SystemActions,
        Self::About,
        Self::Downloads,
        Self::SmallTools,
        Self::ScriptCommands,
        Self::Dictation,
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
            Self::Downloads => "downloads",
            Self::SmallTools => "small-tools",
            Self::ScriptCommands => "script-commands",
            Self::Dictation => "dictation",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Applications => "Applications",
            Self::SystemActions => "System Actions",
            Self::About => "About",
            Self::Downloads => "Downloads",
            Self::SmallTools => "Small Tools",
            Self::ScriptCommands => "Script Commands",
            Self::Dictation => "Dictation",
        }
    }

    pub fn system_image(self) -> &'static str {
        match self {
            Self::General => "switch.2",
            Self::Applications => "square.grid.2x2.fill",
            Self::SystemActions => "bolt.fill",
            Self::About => "info.circle.fill",
            Self::Downloads => "arrow.down.circle.fill",
            Self::SmallTools => "wrench.and.screwdriver.fill",
            Self::ScriptCommands => "terminal.fill",
            Self::Dictation => "waveform",
        }
    }

    pub fn tint(self) -> IconTint {
        match self {
            Self::General | Self::About => IconTint::Gray,
            Self::Applications => IconTint::Cyan,
            Self::SystemActions => IconTint::Orange,
            Self::Downloads => IconTint::Cyan,
            Self::SmallTools => IconTint::Gray,
            Self::ScriptCommands => IconTint::Gray,
            Self::Dictation => IconTint::Cyan,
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
                Tab::Downloads,
                Tab::SmallTools,
                Tab::ScriptCommands,
                Tab::Dictation,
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
