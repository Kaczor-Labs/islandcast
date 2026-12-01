// Ported from the Swift capture reference, Screenshots/ScreenshotsAddon.swift and
// ScreenRecording/ScreenRecordingAddon.swift and ColorPicker/ColorPickerAddon.swift (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b).
// AGPL-3.0-or-later.

use crate::IconTint;
use crate::launcher::index::{Entry, Kind};

use super::Command;

impl Command {
    /// Resolve a launcher entry ID to the capture command that owns it.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|command| command.id() == id)
    }

    /// The command's launcher and Settings icon.
    pub fn icon(self) -> (&'static str, IconTint) {
        let symbol = match self {
            Self::Area => "camera.viewfinder",
            Self::Screen => "camera",
            Self::Edit => "pencil.tip.crop.circle",
            Self::Text => "text.viewfinder",
            Self::RecordArea => "rectangle.dashed.badge.record",
            Self::RecordWindow => "macwindow",
            Self::RecordScreen => "record.circle",
            Self::PickColor => "eyedropper",
        };
        (symbol, IconTint::Blue)
    }

    /// Build this capture command's launcher row.
    pub fn entry(self) -> Entry {
        let mut entry = Entry::new(self.id(), self.title(), Kind::Command);
        entry.keywords = self
            .keywords()
            .iter()
            .map(|term| (*term).to_owned())
            .collect();
        entry.build_search_profile();
        entry
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_rows_preserve_dispatch_ids_symbols_and_search_terms() {
        let symbols = [
            "camera.viewfinder",
            "camera",
            "pencil.tip.crop.circle",
            "text.viewfinder",
            "rectangle.dashed.badge.record",
            "macwindow",
            "record.circle",
            "eyedropper",
        ];
        for (command, symbol) in Command::ALL.into_iter().zip(symbols) {
            let row = command.entry();
            assert_eq!(Command::from_id(&row.id), Some(command));
            assert_eq!(command.icon().0, symbol, "{}", row.name);
            assert_eq!(row.keywords, command.keywords(), "{}", row.name);
        }
    }
}
