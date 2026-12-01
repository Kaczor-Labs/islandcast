// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// c2690533874e22df6bef89e8288b2e4e246bc258 (v0.17.0), Tinycast/DesignSystem/IconTint.swift,
// IconTile.swift (`Paint`), Theme.swift (`Theme.IconTile`) and
// Tinycast/Platform/Images/SystemIconTheme.swift. AGPL-3.0-or-later.
//
// Changed in the port: the surface is always dark, and the accent or preset tint is resolved to
// one colour when the style is read.

/// The colour of an icon tile, named rather than valued; [`IconStyle::paint`] gives its colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IconTint {
    Gray,
    Graphite,
    Blue,
    Cyan,
    Mint,
    Green,
    Yellow,
    Orange,
    Red,
    Pink,
    Purple,
    Indigo,
    Brown,
}

/// An sRGB colour: red, green, blue and alpha, each 0–255.
pub type Rgba = [u8; 4];

/// A vertical gradient.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ramp {
    pub top: Rgba,
    pub bottom: Rgba,
}

/// A tile's ground and the ink of its glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TilePaint {
    pub ground: Ramp,
    pub ink: Ramp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Material {
    Regular,
    Clear,
    Tinted,
}

/// The icon and widget style set in System Settings › Appearance. Tiles follow it, so they sit
/// among applications' icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IconStyle {
    material: Material,
    dark: bool,
    /// The colour of the tinted material.
    tint: Rgba,
}

impl IconStyle {
    /// Colourful tiles with white glyphs: the style when the system names none.
    pub const STANDARD: Self = Self {
        material: Material::Regular,
        dark: false,
        tint: [0, 0, 0, 255],
    };

    /// From the global defaults `AppleIconAppearanceTheme`, `AppleIconAppearanceTintColor` and
    /// `AppleIconAppearanceCustomTintColor`; `accent` is the system accent colour.
    pub fn from_defaults(
        theme: Option<&str>,
        tint: Option<&str>,
        custom: Option<&str>,
        accent: Rgba,
    ) -> Self {
        let parsed = theme.and_then(|theme| {
            [Material::Regular, Material::Clear, Material::Tinted]
                .into_iter()
                .find_map(|material| {
                    // Automatic follows the surface, which is always dark here.
                    let dark = match theme.strip_prefix(material_name(material))? {
                        "Light" => false,
                        "Dark" | "Automatic" => true,
                        _ => return None,
                    };
                    Some((material, dark))
                })
        });
        let Some((material, dark)) = parsed else {
            return Self::STANDARD;
        };
        let tint = match (tint, custom) {
            _ if material != Material::Tinted => accent,
            (Some("Other"), Some(custom)) => parse_custom(custom).unwrap_or(accent),
            (Some(preset), _) => preset_swatch(preset, dark).map_or(accent, opaque),
            (None, _) => accent,
        };
        Self {
            material,
            dark,
            tint,
        }
    }

    pub fn paint(self, tint: IconTint) -> TilePaint {
        let white = ramp(0x00FF_FFFF, 0x00FF_FFFF);
        let dark_ground = ramp(0x002E_2E31, 0x000F_0F10);
        let tinted = Ramp {
            top: mix_white(self.tint, 0.2),
            bottom: self.tint,
        };
        let (ground, ink) = match (self.material, self.dark) {
            (Material::Regular, false) => (fill(tint), white),
            // Graphite's ramp is the dark ground's own, so there its glyph lifts to gray.
            (Material::Regular, true) if tint == IconTint::Graphite => {
                (dark_ground, fill(IconTint::Gray))
            }
            (Material::Regular, true) => (dark_ground, fill(tint)),
            (Material::Clear, false) => (
                ramp(0x007D_7D7D, 0x007D_7D7D),
                ramp(0x00FC_FCFC, 0x00DC_DCDC),
            ),
            (Material::Clear, true) => (
                ramp(0x002B_2B2B, 0x002B_2B2B),
                ramp(0x00F7_F7F7, 0x00C8_C8C8),
            ),
            (Material::Tinted, false) => (tinted, white),
            (Material::Tinted, true) => (dark_ground, tinted),
        };
        TilePaint { ground, ink }
    }
}

fn material_name(material: Material) -> &'static str {
    match material {
        Material::Regular => "Regular",
        Material::Clear => "Clear",
        Material::Tinted => "Tinted",
    }
}

/// Four numbers 0–1 separated by spaces, as System Settings writes a custom tint.
fn parse_custom(custom: &str) -> Option<Rgba> {
    let fields: Vec<&str> = custom.split_whitespace().collect();
    if fields.len() != 4 {
        return None;
    }
    let mut rgba = [0; 4];
    for (channel, field) in rgba.iter_mut().zip(fields) {
        let value: f64 = field.parse().ok()?;
        if !(0.0..=1.0).contains(&value) {
            return None;
        }
        *channel = (value * 255.0).round() as u8;
    }
    Some(rgba)
}

fn preset_swatch(preset: &str, dark: bool) -> Option<u32> {
    Some(match preset {
        "Red" if dark => 0x00FF_5257,
        "Red" => 0x00E0_383E,
        "Orange" => 0x00F7_821B,
        "Yellow" if dark => 0x00FF_C600,
        "Yellow" => 0x00FF_C726,
        "Green" => 0x0062_BA46,
        "Blue" => 0x0000_7AFF,
        "Purple" if dark => 0x00A5_50A7,
        "Purple" => 0x0095_3D96,
        "Pink" => 0x00F7_4F9E,
        "Graphite" if dark => 0x008C_8C8C,
        "Graphite" => 0x0098_9898,
        _ => return None,
    })
}

/// The same in every style: a saturated tile carries its own contrast against white ink.
fn fill(tint: IconTint) -> Ramp {
    match tint {
        IconTint::Gray => ramp(0x00A9_A9AF, 0x0077_777D),
        IconTint::Graphite => ramp(0x0055_555B, 0x001F_1F22),
        IconTint::Blue => ramp(0x004A_A3FF, 0x000B_6BF5),
        IconTint::Cyan => ramp(0x005C_C8F7, 0x001B_9BE0),
        IconTint::Mint => ramp(0x0056_D6C4, 0x0012_B2A0),
        IconTint::Green => ramp(0x005F_DD70, 0x002D_BB49),
        IconTint::Yellow => ramp(0x00FF_D43B, 0x00F5_AB00),
        IconTint::Orange => ramp(0x00FF_AD42, 0x00FF_8600),
        IconTint::Red => ramp(0x00FF_6A60, 0x00EE_3B31),
        IconTint::Pink => ramp(0x00FF_6B87, 0x00F5_2E57),
        IconTint::Purple => ramp(0x00C9_6BF7, 0x00A2_35DB),
        IconTint::Indigo => ramp(0x0085_83FF, 0x0054_51E0),
        IconTint::Brown => ramp(0x00C2_A07A, 0x0096_744F),
    }
}

fn opaque(rgb: u32) -> Rgba {
    let [_, red, green, blue] = rgb.to_be_bytes();
    [red, green, blue, 255]
}

fn ramp(top: u32, bottom: u32) -> Ramp {
    Ramp {
        top: opaque(top),
        bottom: opaque(bottom),
    }
}

fn mix_white(color: Rgba, share: f32) -> Rgba {
    let [red, green, blue, alpha] = color;
    let lift = |channel: u8| {
        let channel = f32::from(channel);
        (channel + (255.0 - channel) * share).round() as u8
    };
    [lift(red), lift(green), lift(blue), alpha]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launcher::command::Command;
    use crate::settings::tab::Tab;

    #[test]
    fn tiles_follow_the_system_icon_style() {
        let accent = [0, 122, 255, 255];
        let standard = IconStyle::from_defaults(None, None, None, accent);
        assert_eq!(standard, IconStyle::STANDARD);
        let blue = standard.paint(IconTint::Blue);
        assert_eq!(blue.ground, ramp(0x004A_A3FF, 0x000B_6BF5));
        assert_eq!(blue.ink, ramp(0x00FF_FFFF, 0x00FF_FFFF));
        let clear = IconStyle::from_defaults(Some("ClearDark"), None, None, accent);
        let red = clear.paint(IconTint::Red);
        assert_eq!(red.ground, ramp(0x002B_2B2B, 0x002B_2B2B));
        assert_eq!(red.ink, ramp(0x00F7_F7F7, 0x00C8_C8C8));
        let dark = IconStyle::from_defaults(Some("RegularDark"), None, None, accent);
        assert_eq!(dark.paint(IconTint::Graphite).ink, fill(IconTint::Gray));
        let tinted =
            IconStyle::from_defaults(Some("TintedDark"), Some("Other"), Some("1 0 0 1"), accent);
        assert_eq!(tinted.paint(IconTint::Blue).ink.bottom, [255, 0, 0, 255]);
        let unknown = IconStyle::from_defaults(Some("TintedDusk"), None, None, accent);
        assert_eq!(unknown, IconStyle::STANDARD);
    }

    // Tinycast v0.17.0: Features/Settings/SettingsTab.swift and Launcher/Model/CommandID.swift.
    #[test]
    fn tab_and_command_icons_match_the_reference() {
        use IconTint::*;
        let tabs = [
            (Tab::General, "switch.2", Gray),
            (Tab::Applications, "square.grid.2x2.fill", Cyan),
            (Tab::SystemActions, "bolt.fill", Orange),
            (Tab::ScriptCommands, "terminal.fill", Graphite),
            (Tab::Quicklinks, "link", Blue),
            (Tab::Clipboard, "list.clipboard.fill", Indigo),
            (Tab::Snippets, "curlybraces", Brown),
            (Tab::FileSearch, "doc.text.magnifyingglass", Blue),
            (Tab::WindowManagement, "macwindow", Mint),
            (Tab::Emoji, "face.smiling.inverse", Orange),
            (Tab::Backup, "arrow.up.arrow.down.circle.fill", Cyan),
            (Tab::About, "info.circle.fill", Gray),
        ];
        for (tab, symbol, tint) in tabs {
            assert_eq!((tab.system_image(), tab.tint()), (symbol, tint), "{tab:?}");
        }
        let commands = [
            (Command::Settings, "gearshape.fill", Gray),
            (Command::About, "info.circle.fill", Gray),
            (Command::Quit, "power", Red),
            (Command::SearchEmoji, "face.smiling.inverse", Orange),
            (Command::SearchFiles, "doc.text.magnifyingglass", Blue),
            (Command::CreateQuicklink, "link.badge.plus", Blue),
            (Command::SearchQuicklinks, "link", Blue),
            (
                Command::ImportQuicklinks,
                "square.and.arrow.down.fill",
                Blue,
            ),
            (Command::ExportQuicklinks, "square.and.arrow.up.fill", Blue),
            (Command::SearchSnippets, "curlybraces", Brown),
            (
                Command::CreateSnippet,
                "plus.rectangle.on.rectangle.fill",
                Brown,
            ),
            (Command::ClipboardHistory, "list.clipboard.fill", Indigo),
            (
                Command::PasteSequentially,
                "arrow.right.doc.on.clipboard",
                Indigo,
            ),
        ];
        for (command, symbol, tint) in commands {
            assert_eq!(
                (command.sf_symbol(), command.tint()),
                (symbol, tint),
                "{command:?}"
            );
        }
    }
}
