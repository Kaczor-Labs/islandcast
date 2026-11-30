use crate::Rect;

const MIN_ROW_OVERLAP: f64 = 0.5;
const PARAGRAPH_GAP: f64 = 0.8;

/// The best recognized candidate and its top-left-origin normalized bounds.
#[derive(Clone, Debug, PartialEq)]
pub struct Observation {
    /// Recognized text before whitespace trimming.
    pub text: String,
    /// Bounds with positive downwards coordinates.
    pub bounds: Rect,
}

/// Combine nonblank observations in reading order, retaining visible paragraph gaps.
pub fn order_text(mut observations: Vec<Observation>) -> String {
    observations.retain(|entry| !entry.text.trim().is_empty() && super::image::valid(entry.bounds));
    observations.sort_by(|a, b| {
        let middle = |r: Rect| r.y + r.height / 2.0;
        middle(a.bounds).total_cmp(&middle(b.bounds))
    });
    let mut lines = Vec::new();
    let mut observations = observations.into_iter().peekable();
    let mut previous: Option<(f64, f64)> = None;
    while let Some(first) = observations.next() {
        let bounds = first.bounds;
        let mut row = vec![first];
        let shares_row = |next: &Observation| {
            let other = next.bounds;
            let overlap =
                (bounds.y + bounds.height).min(other.y + other.height) - bounds.y.max(other.y);
            overlap >= MIN_ROW_OVERLAP * bounds.height.min(other.height)
        };
        while let Some(entry) = observations.next_if(shares_row) {
            row.push(entry);
        }
        let top = row
            .iter()
            .map(|entry| entry.bounds.y)
            .fold(f64::INFINITY, f64::min);
        let bottom = row
            .iter()
            .map(|entry| entry.bounds.y + entry.bounds.height)
            .fold(0.0, f64::max);
        if previous.is_some_and(|(bottom, height)| top - bottom > PARAGRAPH_GAP * height) {
            lines.push(String::new());
        }
        row.sort_by(|a, b| a.bounds.x.total_cmp(&b.bounds.x));
        lines.push(
            row.iter()
                .map(|entry| entry.text.trim())
                .collect::<Vec<_>>()
                .join(" "),
        );
        previous = Some((bottom, bottom - top));
    }
    lines.join("\n")
}

/// Keep supported language hints in system preference order, with at most one per language.
pub fn preferred_languages(preferred: &[String], supported: &[String]) -> Vec<String> {
    fn language(tag: &str) -> &str {
        tag.split(['-', '_']).next().unwrap_or(tag)
    }

    let mut result: Vec<String> = Vec::new();
    for tag in preferred {
        let code = language(tag);
        if result
            .iter()
            .any(|value| language(value).eq_ignore_ascii_case(code))
        {
            continue;
        }
        if let Some(value) = supported
            .iter()
            .find(|value| language(value).eq_ignore_ascii_case(code))
        {
            result.push(value.clone());
        }
    }
    result
}

/// Text representations for picked sRGB colors.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ColorFormat {
    /// Uppercase hexadecimal RGB.
    #[default]
    Hex,
    /// Integer RGB channels.
    Rgb,
    /// Hue, saturation and lightness with up to one decimal.
    Hsl,
    /// SwiftUI color initializer with three decimal places.
    SwiftUi,
}

#[cfg(feature = "storage")]
impl ColorFormat {
    pub(super) fn from_storage(value: i64) -> Self {
        match value {
            1 => Self::Rgb,
            2 => Self::Hsl,
            3 => Self::SwiftUi,
            _ => Self::Hex,
        }
    }

    pub(super) fn storage(self) -> i64 {
        match self {
            Self::Hex => 0,
            Self::Rgb => 1,
            Self::Hsl => 2,
            Self::SwiftUi => 3,
        }
    }
}

/// An sRGB color, with finite channels clamped to the standard range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color([f64; 3]);

impl Color {
    /// Construct a color from finite sRGB components.
    pub fn from_srgb(channels: [f64; 3]) -> Option<Self> {
        channels
            .iter()
            .all(|value| value.is_finite())
            .then(|| Self(channels.map(|value| value.clamp(0.0, 1.0))))
    }

    /// Read a six-digit RGB code, returning none for invalid history entries.
    pub fn from_hex(hex: &str) -> Option<Self> {
        let hex = hex.strip_prefix('#')?;
        if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let value = u32::from_str_radix(hex, 16).ok()?;
        Some(Self(
            [16, 8, 0].map(|shift| f64::from((value >> shift) & 255) / 255.0),
        ))
    }

    /// Rounded sRGB channels suitable for drawing a swatch.
    pub fn rgb8(self) -> [u8; 3] {
        self.0.map(|value| (value * 255.0).round() as u8)
    }

    /// Format the color in the current Settings format.
    pub fn format(self, format: ColorFormat) -> String {
        let [red, green, blue] = self.0;
        match format {
            ColorFormat::Hex => {
                let [r, g, b] = self.rgb8();
                format!("#{r:02X}{g:02X}{b:02X}")
            }
            ColorFormat::Rgb => {
                let [r, g, b] = self.rgb8();
                format!("rgb({r}, {g}, {b})")
            }
            ColorFormat::Hsl => {
                let max = red.max(green).max(blue);
                let min = red.min(green).min(blue);
                let delta = max - min;
                let light = (max + min) / 2.0;
                let (hue, saturation) = if delta == 0.0 {
                    (0.0, 0.0)
                } else {
                    let sector = if max == red {
                        (green - blue) / delta
                    } else if max == green {
                        (blue - red) / delta + 2.0
                    } else {
                        (red - green) / delta + 4.0
                    };
                    (
                        sector.rem_euclid(6.0) * 60.0,
                        delta / (1.0 - (2.0 * light - 1.0).abs()),
                    )
                };
                let decimal = |value: f64| {
                    let rounded = (value * 10.0).round() / 10.0;
                    if rounded.fract() == 0.0 {
                        format!("{rounded:.0}")
                    } else {
                        format!("{rounded:.1}")
                    }
                };
                format!(
                    "hsl({}deg, {}%, {}%)",
                    decimal(hue),
                    decimal(saturation * 100.0),
                    decimal(light * 100.0)
                )
            }
            ColorFormat::SwiftUi => {
                format!("Color(red: {red:.3}, green: {green:.3}, blue: {blue:.3})")
            }
        }
    }
}
