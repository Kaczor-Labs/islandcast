//! The comment header that makes a file a script command.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::ARGUMENT_LIMIT;

/// What the launcher does with a finished run's output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Silent,
    Compact,
    FullOutput,
    IslandCard,
}

impl Mode {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "silent" => Some(Self::Silent),
            // Raycast's inline mode re-runs on a timer. Islandcast never polls, so it runs once.
            "compact" | "inline" => Some(Self::Compact),
            "fullOutput" => Some(Self::FullOutput),
            "islandCard" => Some(Self::IslandCard),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArgumentKind {
    #[default]
    Text,
    Password,
    Dropdown,
}

/// One declared `argumentN`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArgumentSpec {
    pub kind: ArgumentKind,
    pub placeholder: String,
    pub optional: bool,
    pub percent_encoded: bool,
    /// A dropdown's values, in order.
    pub options: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawArgument {
    #[serde(rename = "type", default)]
    kind: ArgumentKind,
    placeholder: Option<String>,
    #[serde(default)]
    optional: bool,
    #[serde(default)]
    percent_encoded: bool,
    #[serde(default)]
    data: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    value: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub title: String,
    pub mode: Mode,
    pub description: Option<String>,
    pub package_name: Option<String>,
    pub icon: Option<String>,
    pub arguments: Vec<ArgumentSpec>,
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum HeaderError {
    #[error("no @raycast.title")]
    MissingTitle,
    #[error("no @raycast.mode")]
    MissingMode,
    #[error("unknown mode `{0}`")]
    UnknownMode(String),
    #[error("schemaVersion `{0}` is not 1")]
    SchemaVersion(String),
    #[error("argument{0} is not a valid argument object")]
    Argument(usize),
    #[error("argument{0} follows a missing argument")]
    ArgumentGap(usize),
    #[error("dropdown argument{0} lists no values")]
    EmptyDropdown(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Namespace {
    Raycast,
    Islandcast,
}

impl Header {
    /// Reads `@raycast.*` and `@islandcast.*` lines; an Islandcast key wins over Raycast's.
    pub fn parse(source: &str) -> Result<Self, HeaderError> {
        let mut raycast = BTreeMap::new();
        let mut own = BTreeMap::new();
        for (namespace, key, value) in source.lines().filter_map(metadata) {
            let keys = match namespace {
                Namespace::Raycast => &mut raycast,
                Namespace::Islandcast => &mut own,
            };
            keys.entry(key).or_insert(value);
        }
        let get = |key: &str| {
            own.get(key)
                .or_else(|| raycast.get(key))
                .copied()
                .filter(|value| !value.is_empty())
        };
        let text = |key: &str| get(key).map(str::to_owned);
        if let Some(version) = get("schemaVersion")
            && version != "1"
        {
            return Err(HeaderError::SchemaVersion(version.into()));
        }
        let title = text("title").ok_or(HeaderError::MissingTitle)?;
        let mode = get("mode").ok_or(HeaderError::MissingMode)?;
        let mode = Mode::parse(mode).ok_or_else(|| HeaderError::UnknownMode(mode.into()))?;
        let mut arguments = Vec::new();
        for number in 1..=ARGUMENT_LIMIT {
            let Some(json) = get(&format!("argument{number}")) else {
                continue;
            };
            if arguments.len() + 1 != number {
                return Err(HeaderError::ArgumentGap(number));
            }
            arguments.push(argument(number, json)?);
        }
        Ok(Self {
            title,
            mode,
            description: text("description"),
            package_name: text("packageName"),
            icon: text("icon"),
            arguments,
        })
    }

    /// The icon as an SF Symbol name. An emoji, file or URL icon falls back to the terminal.
    pub fn symbol(&self) -> &str {
        self.icon
            .as_deref()
            .filter(|icon| {
                icon.split('.').all(|part| {
                    !part.is_empty()
                        && part
                            .bytes()
                            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
                }) && !matches!(
                    icon.rsplit('.').next(),
                    Some("png" | "jpg" | "jpeg" | "svg")
                )
            })
            .unwrap_or("terminal")
    }
}

fn argument(number: usize, json: &str) -> Result<ArgumentSpec, HeaderError> {
    let raw: RawArgument = serde_json::from_str(json).map_err(|_| HeaderError::Argument(number))?;
    let options: Vec<String> = raw.data.into_iter().map(|choice| choice.value).collect();
    if raw.kind == ArgumentKind::Dropdown && options.is_empty() {
        return Err(HeaderError::EmptyDropdown(number));
    }
    let placeholder = raw
        .placeholder
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| format!("Argument {number}"));
    Ok(ArgumentSpec {
        kind: raw.kind,
        placeholder,
        optional: raw.optional,
        percent_encoded: raw.percent_encoded,
        options,
    })
}

/// `# @raycast.key value`, also after `//` or `--` for other languages.
fn metadata(line: &str) -> Option<(Namespace, &str, &str)> {
    let line = line.trim_start();
    let body = line
        .strip_prefix('#')
        .or_else(|| line.strip_prefix("//"))
        .or_else(|| line.strip_prefix("--"))?
        .trim_start();
    let (namespace, rest) = if let Some(rest) = body.strip_prefix("@raycast.") {
        (Namespace::Raycast, rest)
    } else {
        (Namespace::Islandcast, body.strip_prefix("@islandcast.")?)
    };
    let (key, value) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    Some((namespace, key, value.trim()))
}
