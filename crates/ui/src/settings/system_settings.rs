// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Launcher/Settings/SystemSettingsSettingsView.swift. AGPL-3.0-or-later.

use gpui_kit::{Context, Entity, Window};
use islandcast_core::launcher::index::Kind;

use crate::images::Images;
use crate::launcher::{Launcher, settings::Items};

/// The installed System Settings panes use the same filter, aliases and visibility as other entries.
pub fn page(
    launcher: Entity<Launcher>,
    images: Images,
    window: &mut Window,
    cx: &mut Context<Items>,
) -> Items {
    Items::new(launcher, Kind::SystemSettings, images, window, cx)
}
