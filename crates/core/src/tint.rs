// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/DesignSystem/IconTile.swift (`IconTint`). AGPL-3.0-or-later.

/// The colour of an icon tile. The theme holds each tint's gradient.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IconTint {
    Gray,
    Graphite,
    Blue,
    Orange,
    Red,
    Indigo,
    Pink,
    Cyan,
}
