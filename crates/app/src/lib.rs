//! What the app and its screenshot tool share: the clock, the scan and the pictures.

use std::time::{SystemTime, UNIX_EPOCH};

use islandcast_core::launcher::command;
use islandcast_core::launcher::index::{self, Entry, Index};
use islandcast_mac::{SymbolStyle, SymbolWeight};
use islandcast_ui::images::{Glyph, Images, Picture, Request, Weight};

/// Seconds since the Unix epoch, the clock the launcher's ranking reads.
pub fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

/// Reads the applications the search scopes point at into a fresh index, beside the launcher's
/// own commands.
pub fn scan(scopes: &[String]) -> Index {
    let applications = index::scan(
        islandcast_mac::scan_applications(scopes),
        islandcast_mac::abbreviate_path,
    );
    Index::new(applications, launcher_commands())
}

/// The launcher can open with its built-in commands while applications are still being scanned.
pub fn command_index() -> Index {
    Index::new(Vec::new(), launcher_commands())
}

fn launcher_commands() -> Vec<Entry> {
    let mut commands = command::entries();
    // Feature owners publish their commands once their saved enablement has been loaded.
    commands.retain(|entry| {
        matches!(
            command::Command::for_entry_id(&entry.id),
            Some(
                command::Command::Settings
                    | command::Command::About
                    | command::Command::Quit
                    | command::Command::SearchEmoji
                    | command::Command::KillProcess
                    | command::Command::MacTools
                    | command::Command::UndoFinderTweaks
            )
        )
    });
    commands
}

/// Draws the pictures the views ask for, at two pixels per point, with tiles in the system's
/// icon style.
pub fn images() -> Images {
    const SCALE: f64 = 2.0;
    Images::new(|request| match request {
        Request::Symbol {
            name,
            size,
            weight,
            ink,
            glyph,
        } => {
            let weight = match weight {
                Weight::Regular => SymbolWeight::Regular,
                Weight::Medium => SymbolWeight::Medium,
                Weight::Semibold => SymbolWeight::Semibold,
            };
            let symbol = islandcast_mac::symbol_image(
                name,
                f64::from(*size) / 10.0,
                weight,
                [ink.top, ink.bottom].map(|color| color.map(|channel| f64::from(channel) / 255.0)),
                SCALE,
                match glyph {
                    Glyph::Plain => SymbolStyle::Plain,
                    Glyph::Tile => SymbolStyle::Tile,
                },
            )?;
            Some(Picture {
                png: symbol.png,
                width: symbol.width as f32,
                height: symbol.height as f32,
            })
        }
        Request::FileIcon { path, points } => {
            let png = islandcast_mac::file_icon_png(path, f64::from(*points) * SCALE)?;
            let side = *points as f32;
            Some(Picture {
                png,
                width: side,
                height: side,
            })
        }
    })
    .with_icon_style(islandcast_mac::icon_style())
}
