// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tinycast/Features/Clipboard/Model/{ClipboardStore,ClipboardFilter,ColorValue,ClipDragPayload}.swift.

use std::path::PathBuf;

use csscolorparser::Color;
use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;
use url::Url;

/// Maximum number of grapheme clusters in captured or edited text.
pub const MAX_TEXT_LENGTH: usize = 32_000;

pub(super) fn valid_text(text: &str) -> bool {
    text.graphemes(true).nth(MAX_TEXT_LENGTH).is_none()
}

/// Stable identity of a stored item across edits, pins and promotions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EntryId(pub(super) i64);

/// The stored payload of an item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Text(String),
    File(PathBuf),
    Image(PathBuf),
}

/// The exclusive types available in history search.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TypeFilter {
    #[default]
    All,
    Text,
    Image,
    File,
    Color,
    Link,
    Email,
}

/// A stored history row with Unix timestamps in milliseconds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: EntryId,
    pub content: Content,
    pub copied_at: i64,
    pub source: Option<String>,
    pub pinned_at: Option<i64>,
}

/// Local day boundaries supplied by the caller in Unix milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Calendar {
    pub today: i64,
    pub yesterday: i64,
    pub this_week: i64,
    pub this_month: i64,
}

/// The history section a row belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Pinned,
    Today,
    Yesterday,
    ThisWeek,
    ThisMonth,
    Earlier,
}

impl Entry {
    /// Derives the row type from its content for filtering and previews.
    pub fn kind(&self) -> TypeFilter {
        match &self.content {
            Content::Text(text) => classify(text),
            Content::File(_) => TypeFilter::File,
            Content::Image(_) => TypeFilter::Image,
        }
    }

    /// Returns the section based on the caller's local calendar boundaries.
    pub fn group(&self, calendar: Calendar) -> Group {
        if self.pinned_at.is_some() {
            Group::Pinned
        } else if self.copied_at >= calendar.today {
            Group::Today
        } else if self.copied_at >= calendar.yesterday {
            Group::Yesterday
        } else if self.copied_at >= calendar.this_week {
            Group::ThisWeek
        } else if self.copied_at >= calendar.this_month {
            Group::ThisMonth
        } else {
            Group::Earlier
        }
    }

    /// Returns an excerpt bounded to 200 graphemes, an image label or the file basename.
    pub fn excerpt(&self) -> String {
        match &self.content {
            Content::Text(text) => text
                .graphemes(true)
                .take(200)
                .collect::<String>()
                .replace(['\n', '\r'], " "),
            Content::Image(_) => "Image".into(),
            Content::File(path) => path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into(),
        }
    }

    /// Counts grapheme clusters and whitespace-separated words for a text information row.
    pub fn text_counts(&self) -> Option<(usize, usize)> {
        let Content::Text(text) = &self.content else {
            return None;
        };
        Some((
            text.graphemes(true).count(),
            text.split_whitespace().count(),
        ))
    }

    /// Returns the original color token rendered as RGBA, including transparency.
    pub fn color(&self) -> Option<[f32; 4]> {
        let Content::Text(text) = &self.content else {
            return None;
        };
        parse_color(text).map(|color| color.to_array())
    }

    /// Returns a URL for link drags when the saved token parses as a URL.
    pub fn link(&self) -> Option<String> {
        let Content::Text(text) = &self.content else {
            return None;
        };
        if classify(text) != TypeFilter::Link {
            return None;
        }
        let text = text.trim();
        if text.contains("://") {
            Url::parse(text).ok().map(|_| text.to_owned())
        } else {
            let link = format!("https://{text}");
            Url::parse(&link).ok().map(|_| link)
        }
    }
}

fn classify(text: &str) -> TypeFilter {
    if text.len() > 2_048 {
        return TypeFilter::Text;
    }
    let text = text.trim();
    if parse_color(text).is_some() {
        return TypeFilter::Color;
    }
    if text.chars().any(char::is_whitespace) {
        return TypeFilter::Text;
    }
    if text
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("mailto:"))
    {
        return TypeFilter::Email;
    }
    if let Some((scheme, _)) = text.split_once("://")
        && !scheme.is_empty()
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphabetic() || b"+.-".contains(&b))
    {
        return TypeFilter::Link;
    }
    if let Some((name, host)) = text.split_once('@')
        && !name.is_empty()
        && host_suffix(host).is_some()
    {
        return TypeFilter::Email;
    }
    let host = text.split(['/', '?', '#', ':']).next().unwrap_or_default();
    if host
        .get(..4)
        .is_some_and(|s| s.eq_ignore_ascii_case("www."))
        || (!host.bytes().any(|b| b.is_ascii_uppercase())
            && host_suffix(host).is_some_and(|tld| {
                COMMON_DOMAINS
                    .split_ascii_whitespace()
                    .any(|suffix| tld == suffix)
            }))
    {
        return TypeFilter::Link;
    }
    TypeFilter::Text
}

const COMMON_DOMAINS: &str = "ai app ar at au be biz br ca ch cn co com cz de dev dk edu es eu fi fr gg gov hk ie info io it jp kr ly me mx net nl no nz org ru se sg to tr tv ua uk us xyz za";

fn host_suffix(host: &str) -> Option<&str> {
    let (_, suffix) = host.rsplit_once('.')?;
    (suffix.len() >= 2
        && suffix.bytes().all(|b| b.is_ascii_alphabetic())
        && host.split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        }))
    .then_some(suffix)
}

fn parse_color(text: &str) -> Option<Color> {
    let text = text.trim();
    if text.len() > 64 {
        return None;
    }
    let text = text.to_ascii_lowercase();
    if let Some(hex) = text.strip_prefix('#') {
        return (matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| text.parse().ok())
            .flatten();
    }
    let (function, values) = text.strip_suffix(')')?.split_once('(')?;
    if !matches!(function, "rgb" | "rgba" | "hsl" | "hsla" | "oklch") {
        return None;
    }
    let channels: Vec<_> = if values.contains(',') {
        if values.contains('/') {
            return None;
        }
        values.split(',').map(str::trim).collect()
    } else {
        let (body, alpha) = values
            .split_once('/')
            .map_or((values, None), |(body, alpha)| (body, Some(alpha)));
        let mut channels: Vec<_> = body.split_whitespace().collect();
        if channels.len() != 3 {
            return None;
        }
        channels.extend(alpha.map(str::trim));
        channels
    };
    let (a, b, c, opacity) = match channels.as_slice() {
        [a, b, c] => (*a, *b, *c, 1.),
        [a, b, c, alpha] => (*a, *b, *c, component(alpha, 1.)?),
        _ => return None,
    };
    match function {
        "rgb" | "rgba" => Some(Color::new(
            component(a, 255.)? as f32,
            component(b, 255.)? as f32,
            component(c, 255.)? as f32,
            opacity as f32,
        )),
        "hsl" | "hsla" if b.ends_with('%') && c.ends_with('%') => Some(Color::from_hsla(
            angle(a)? as f32,
            component(b, 1.)?.clamp(0., 1.) as f32,
            component(c, 1.)?.clamp(0., 1.) as f32,
            opacity.clamp(0., 1.) as f32,
        )),
        "oklch" => {
            let hue = angle(c)?.to_radians();
            let chroma = component(b, 1.)?.max(0.) * if b.ends_with('%') { 0.4 } else { 1. };
            let lightness = component(a, 1.)?;
            let (a, b) = (chroma * hue.cos(), chroma * hue.sin());
            // csscolorparser 0.6 OKLab coefficients in f64; 0.9's newer ones shift channels.
            let l = (lightness + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
            let m = (lightness - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
            let s = (lightness - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
            let srgb = |x: f64| {
                (if x >= 0.003_130_8 {
                    1.055 * x.powf(1. / 2.4) - 0.055
                } else {
                    12.92 * x
                }) as f32
            };
            Some(Color::new(
                srgb(4.076_724_529_3 * l - 3.307_216_882_7 * m + 0.230_759_054_4 * s),
                srgb(-1.268_143_773_1 * l + 2.609_332_323_1 * m - 0.341_134_429 * s),
                srgb(-0.004_111_988_5 * l - 0.703_476_309_8 * m + 1.706_862_568_9 * s),
                opacity as f32,
            ))
        }
        _ => None,
    }
}

fn component(text: &str, scale: f64) -> Option<f64> {
    if !text
        .bytes()
        .all(|c| c.is_ascii_digit() || b".-%".contains(&c))
    {
        return None;
    }
    let (text, divisor) = text
        .strip_suffix('%')
        .map_or((text, scale), |text| (text, 100.));
    let value = text.parse::<f64>().ok()? / divisor;
    value.is_finite().then_some(value)
}

fn angle(text: &str) -> Option<f64> {
    let value = text.trim_end_matches("deg").parse::<f64>().ok()?;
    value.is_finite().then(|| value.rem_euclid(360.))
}

/// Configurable action for Return, double-click and pin shortcuts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PasteAction {
    #[default]
    Paste,
    Copy,
    PlainText,
}

/// The three Return variants in the History view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReturnKey {
    Default,
    Command,
    ControlCommand,
}

impl PasteAction {
    /// Resolves Return modifiers and the unavailable plain-text action for images.
    pub fn resolve(self, key: ReturnKey, entry: &Entry) -> Self {
        let image = matches!(entry.content, Content::Image(_));
        let default = if image && self == Self::PlainText {
            Self::Paste
        } else {
            self
        };
        let alternate = if default == Self::Copy {
            Self::Paste
        } else {
            Self::Copy
        };
        match key {
            ReturnKey::Default => default,
            ReturnKey::Command => alternate,
            ReturnKey::ControlCommand if image => alternate,
            ReturnKey::ControlCommand if default == Self::PlainText => Self::Paste,
            ReturnKey::ControlCommand => Self::PlainText,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_edge_inputs_keep_their_rgba() {
        for (text, expected) in [
            ("hsl(0, 150%, 50%)", [1., 0., 0., 1.]),
            ("hsl(-30, 50%, 50%)", [0.75, 0.25, 0.5, 1.]),
            (
                "oklch(70% 0.1 200 / 50%)",
                [0.252_038_75, 0.694_255_4, 0.716_847_4, 0.5],
            ),
        ] {
            let entry = Entry {
                id: EntryId(1),
                content: Content::Text(text.to_owned()),
                copied_at: 0,
                source: None,
                pinned_at: None,
            };
            let rgba = entry.color().expect("color is valid");
            assert_eq!(rgba, expected, "{text}");
        }
    }
}
