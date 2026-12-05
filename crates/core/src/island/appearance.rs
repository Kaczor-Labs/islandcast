//! How the resting pill looks and which display it rests on.

use serde::{Deserialize, Serialize};

use crate::settings::general::or_default;

/// Which display gets the resting pill. Displays are taken in the system's order, primary first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DisplayPolicy {
    /// The first external display; no pill without one.
    #[default]
    ExternalOnly,
    /// The first external display, else the primary display.
    ExternalElseBuiltIn,
    /// The primary display, built-in or external.
    PrimaryDisplay,
}

impl DisplayPolicy {
    pub const ALL: [Self; 3] = [
        Self::ExternalOnly,
        Self::ExternalElseBuiltIn,
        Self::PrimaryDisplay,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::ExternalOnly => "External displays only",
            Self::ExternalElseBuiltIn => "External, else built-in",
            Self::PrimaryDisplay => "Primary display",
        }
    }
}

/// The resting pill's size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PillSize {
    #[default]
    Compact,
    Standard,
    Wide,
}

impl PillSize {
    pub const ALL: [Self; 3] = [Self::Compact, Self::Standard, Self::Wide];

    pub fn width(self) -> f64 {
        match self {
            Self::Compact => 96.0,
            Self::Standard => 116.0,
            Self::Wide => 140.0,
        }
    }

    pub fn height(self) -> f64 {
        match self {
            Self::Compact => 24.0,
            Self::Standard => 26.0,
            Self::Wide => 28.0,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Compact => "Compact",
            Self::Standard => "Standard",
            Self::Wide => "Wide",
        }
    }
}

/// How dark the resting pill's tint is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PillOpacity {
    Subtle,
    #[default]
    Balanced,
    Solid,
}

impl PillOpacity {
    pub const ALL: [Self; 3] = [Self::Subtle, Self::Balanced, Self::Solid];

    pub fn tint_alpha(self) -> f32 {
        match self {
            Self::Subtle => 0.45,
            Self::Balanced => 0.60,
            Self::Solid => 0.82,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Subtle => "Subtle",
            Self::Balanced => "Balanced",
            Self::Solid => "Solid",
        }
    }
}

/// The resting pill's look and placement, stored in settings.json.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Appearance {
    #[serde(deserialize_with = "or_default")]
    pub displays: DisplayPolicy,
    #[serde(deserialize_with = "or_default")]
    pub size: PillSize,
    #[serde(deserialize_with = "or_default")]
    pub opacity: PillOpacity,
}

impl Appearance {
    /// Linux's first-start look: the pill on the primary display, so a laptop alone shows it.
    /// `Default` stays `ExternalOnly`, the macOS behaviour.
    pub fn linux_default() -> Self {
        Self {
            displays: DisplayPolicy::PrimaryDisplay,
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_original_pill() {
        let appearance = Appearance::default();
        assert_eq!(appearance.displays, DisplayPolicy::ExternalOnly);
        assert_eq!(
            (appearance.size.width(), appearance.size.height()),
            (crate::island::PILL_WIDTH, crate::island::PILL_HEIGHT)
        );
        assert_eq!(appearance.opacity.tint_alpha(), 0.60);
    }

    #[test]
    fn linux_defaults_to_the_primary_display_and_macos_does_not() {
        let linux = Appearance::linux_default();
        assert_eq!(linux.displays, DisplayPolicy::PrimaryDisplay);
        assert_eq!(
            linux,
            Appearance {
                displays: DisplayPolicy::PrimaryDisplay,
                ..Appearance::default()
            }
        );
        assert_eq!(Appearance::default().displays, DisplayPolicy::ExternalOnly);

        let notebook = crate::Display {
            frame: crate::Rect {
                x: 0.0,
                y: 0.0,
                width: 1512.0,
                height: 982.0,
            },
            menu_bar_height: 32.0,
            built_in: true,
        };
        assert!(crate::island::pill_frame_with(&[notebook], linux).is_some());
        assert_eq!(crate::island::pill_frame(&[notebook]), None);
        let json = serde_json::to_string(&linux).unwrap();
        assert_eq!(
            json, r#"{"displays":"primaryDisplay","size":"compact","opacity":"balanced"}"#,
            "Linux writes every field, so the policy reads back without the macOS default"
        );
    }

    #[test]
    fn sizes_and_tints_are_fixed() {
        let sizes: Vec<_> = PillSize::ALL
            .iter()
            .map(|size| (size.width(), size.height()))
            .collect();
        assert_eq!(sizes, [(96.0, 24.0), (116.0, 26.0), (140.0, 28.0)]);
        let tints = PillOpacity::ALL.map(PillOpacity::tint_alpha);
        assert_eq!(tints, [0.45, 0.60, 0.82]);
    }

    #[test]
    fn stored_values_round_trip_and_unknown_ones_keep_the_defaults() {
        let wide = Appearance {
            displays: DisplayPolicy::ExternalElseBuiltIn,
            size: PillSize::Wide,
            opacity: PillOpacity::Solid,
        };
        let json = serde_json::to_string(&wide).unwrap();
        assert_eq!(
            json,
            r#"{"displays":"externalElseBuiltIn","size":"wide","opacity":"solid"}"#
        );
        assert_eq!(serde_json::from_str::<Appearance>(&json).unwrap(), wide);
        assert_eq!(
            serde_json::from_str::<Appearance>("{}").unwrap(),
            Appearance::default()
        );
        let newer: Appearance = serde_json::from_str(
            r#"{"displays":"everywhere","size":"wide","opacity":7,"glow":true}"#,
        )
        .unwrap();
        assert_eq!(
            newer,
            Appearance {
                size: PillSize::Wide,
                ..Appearance::default()
            }
        );
    }
}
