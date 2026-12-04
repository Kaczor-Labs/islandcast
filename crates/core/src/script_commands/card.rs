//! The declarative card an `islandCard` script prints as JSON.

use serde::{Deserialize, Serialize};

const TITLE_LIMIT: usize = 80;
const LINE_LIMIT: usize = 120;
const BADGE_LIMIT: usize = 16;
const DETAIL_LIMIT: usize = 2000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    #[default]
    Neutral,
    Info,
    Success,
    Warning,
    Danger,
}

impl Tone {
    fn parse(value: &str) -> Self {
        match value {
            "info" => Self::Info,
            "success" => Self::Success,
            "warning" => Self::Warning,
            "danger" | "error" => Self::Danger,
            _ => Self::Neutral,
        }
    }
}

/// A web link the card opens when clicked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Action {
    pub title: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Card {
    pub title: String,
    pub subtitle: Option<String>,
    /// Always within `0..=1`.
    pub progress: Option<f32>,
    pub badge: Option<String>,
    pub tone: Tone,
    pub detail: Option<String>,
    pub action: Option<Action>,
}

#[derive(Deserialize)]
struct RawCard {
    title: String,
    subtitle: Option<String>,
    progress: Option<f64>,
    badge: Option<String>,
    tone: Option<String>,
    detail: Option<String>,
    action: Option<RawAction>,
    #[serde(default)]
    actions: Vec<RawAction>,
}

#[derive(Deserialize)]
struct RawAction {
    title: Option<String>,
    url: String,
}

impl Card {
    pub fn text(title: String) -> Self {
        Self {
            title: line(&title, TITLE_LIMIT),
            subtitle: None,
            progress: None,
            badge: None,
            tone: Tone::Neutral,
            detail: None,
            action: None,
        }
    }

    /// The pill's width while it shows this card, in points.
    pub fn pill_width(&self) -> f64 {
        let characters = self.title.chars().count()
            + self
                .subtitle
                .as_ref()
                .map_or(0, |text| text.chars().count() + 2)
            + self
                .badge
                .as_ref()
                .map_or(0, |text| text.chars().count() + 3);
        (46.0 + 7.0 * characters as f64).clamp(crate::island::PILL_WIDTH, 460.0)
    }

    /// A JSON object with a title is a card; any other output becomes a text card.
    pub fn from_output(output: &str, fallback_title: &str) -> Self {
        let output = output.trim();
        if output.starts_with('{')
            && let Ok(raw) = serde_json::from_str::<RawCard>(output)
            && !raw.title.trim().is_empty()
        {
            return raw.into();
        }
        let mut lines = output.lines().map(str::trim).filter(|l| !l.is_empty());
        let mut card = Self::text(lines.next().unwrap_or(fallback_title).to_owned());
        let rest: Vec<&str> = lines.collect();
        card.detail = optional(Some(rest.join("\n")), DETAIL_LIMIT, false);
        card
    }
}

impl From<RawCard> for Card {
    fn from(raw: RawCard) -> Self {
        let action = raw
            .action
            .into_iter()
            .chain(raw.actions)
            .find_map(|action| {
                let url = safe_url(&action.url)?;
                Some(Action {
                    title: optional(action.title, TITLE_LIMIT, true)
                        .unwrap_or_else(|| "Open".into()),
                    url,
                })
            });
        Self {
            title: line(&raw.title, TITLE_LIMIT),
            subtitle: optional(raw.subtitle, LINE_LIMIT, true),
            progress: raw
                .progress
                .filter(|value| value.is_finite())
                .map(|value| value.clamp(0.0, 1.0) as f32),
            badge: optional(raw.badge, BADGE_LIMIT, true),
            tone: raw.tone.as_deref().map(Tone::parse).unwrap_or_default(),
            detail: optional(raw.detail, DETAIL_LIMIT, false),
            action,
        }
    }
}

/// Only an `http` or `https` link without credentials; never `file:`, `javascript:` or an app scheme.
fn safe_url(text: &str) -> Option<String> {
    let url = url::Url::parse(text.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.into())
}

fn optional(text: Option<String>, limit: usize, single_line: bool) -> Option<String> {
    let text = text?;
    let text = text.trim();
    (!text.is_empty()).then(|| {
        if single_line {
            line(text, limit)
        } else {
            text.chars().take(limit).collect()
        }
    })
}

pub(crate) fn line_text(text: &str) -> String {
    line(text, LINE_LIMIT)
}

fn line(text: &str, limit: usize) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(limit)
        .collect()
}
