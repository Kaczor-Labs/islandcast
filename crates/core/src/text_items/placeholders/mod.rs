// Ported from Tinycast, Tinycast/Features/Snippets/Model/SnippetTemplateEngine.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

//! Parse templates once, collect their inputs and expand against one captured context.

mod parse;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use unicode_segmentation::UnicodeSegmentation as _;

use super::fold;

/// User-entered values keyed by the exact argument names displayed in the prompt.
pub type Arguments = BTreeMap<String, String>;

/// One field in the order it first appears in the expanded template.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Argument {
    /// Case-sensitive key shared by every occurrence.
    pub name: String,
    /// Choices supplied by the template, in order.
    pub options: Vec<String>,
    /// Value offered when the field first opens.
    pub default: Option<String>,
    /// Whether at least one occurrence has no default.
    pub required: bool,
}

impl Argument {
    /// Whether a supplied value matches the field's choices.
    pub fn allows_choice(&self, value: &str) -> bool {
        self.options.is_empty() || self.options.iter().any(|option| option == value)
    }
}

/// How to interpret an argument supplied as an empty string.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BlankArgument {
    /// Treat a blank or whitespace-only quicklink field as absent.
    UseDefault,
    /// Keep a submitted snippet field verbatim, including an empty string.
    Keep,
}

/// Plain-text values captured at the start of an activation.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TextContext {
    clipboard: Vec<String>,
    /// Text selected in the delivery target when expansion began.
    pub selection: String,
}

impl TextContext {
    /// Capture the current clipboard followed by up to 20 newest history entries.
    pub fn new(current: Option<String>, history: &[String], selection: String) -> Self {
        let mut clipboard: Vec<_> = history.iter().take(20).cloned().collect();
        if let Some(current) = current
            && clipboard.first() != Some(&current)
        {
            clipboard.insert(0, current);
        }
        Self {
            clipboard,
            selection,
        }
    }
}

/// Default display style of a clock value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DatePart {
    /// Medium date.
    Date,
    /// Short time.
    Time,
    /// Medium date and short time.
    DateTime,
    /// Full weekday name.
    Weekday,
}

/// Calendar field for one relative adjustment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DateField {
    /// Minutes.
    Minute,
    /// Hours.
    Hour,
    /// Days.
    Day,
    /// Months.
    Month,
    /// Years.
    Year,
}

/// One signed calendar adjustment applied before formatting.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DateOffset {
    /// Number of calendar units to add.
    pub amount: i32,
    /// Unit to adjust.
    pub field: DateField,
}

/// Formatting requested by a date or time placeholder.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DateRequest {
    /// Style when no explicit format is supplied.
    pub part: DatePart,
    /// Optional Unicode date pattern.
    pub format: Option<String>,
    /// Optional locale override for rendering.
    pub locale: Option<String>,
    /// Calendar additions applied in written order.
    pub offsets: Vec<DateOffset>,
}

/// Supplies formatted dates from a captured clock and a fresh identifier per UUID token.
pub trait DynamicValues {
    /// Render a clock token using the locale, calendar and zone captured for this run.
    fn format_date(&self, request: &DateRequest) -> String;

    /// Produce a fresh UUID as text.
    fn uuid(&self) -> String;
}

/// Readable snippet data eligible for name and keyword lookups.
#[derive(Clone, Copy, Debug)]
pub(super) struct Reference<'a> {
    pub id: &'a Path,
    pub name: &'a str,
    pub keyword: Option<&'a str>,
    pub body: &'a str,
}

/// Compiled text with argument, clipboard, selection and clock requirements.
#[derive(Debug)]
pub struct Template<'a> {
    parts: Vec<(&'a str, Option<Token>)>,
    encode: bool,
}

impl<'a> Template<'a> {
    /// Compile a destination template with automatic URL encoding outside absolute and tilde paths.
    pub fn quicklink(source: &'a str) -> Self {
        let path = source.trim_start();
        Self {
            parts: parse::tokens(source).collect(),
            encode: !(path.starts_with('/') || path.trim_end() == "~" || path.starts_with("~/")),
        }
    }

    pub(super) fn snippet(root: Reference<'a>, references: &[Reference<'a>]) -> Self {
        let mut parts = Vec::new();
        add_snippet(root.body, references, &mut vec![root.id], &mut parts);
        Self {
            parts,
            encode: false,
        }
    }

    /// Collect argument fields in traversal order without capturing or formatting any values.
    pub fn arguments(&self) -> Vec<Argument> {
        let mut fields: Vec<Argument> = Vec::new();
        for (_, token) in &self.parts {
            let Some(Token::Argument(argument, _)) = token else {
                continue;
            };
            if let Some(field) = fields.iter_mut().find(|field| field.name == argument.name) {
                field.required |= argument.default.is_none();
            } else {
                fields.push(Argument {
                    name: argument.name.clone(),
                    options: argument.options.clone(),
                    default: argument.default.clone(),
                    required: argument.default.is_none(),
                });
            }
        }
        fields
    }

    /// Collect fields that need a value or were given a value outside their options.
    pub fn missing_arguments(&self, values: &Arguments, blank: BlankArgument) -> Vec<Argument> {
        self.arguments()
            .into_iter()
            .filter(|field| match supplied(values, &field.name, blank) {
                Some(value) => !field.allows_choice(value),
                None => field.required,
            })
            .collect()
    }

    /// Indicate whether the activation needs selected text.
    pub fn reads_selection(&self) -> bool {
        self.parts
            .iter()
            .any(|(_, token)| matches!(token, Some(Token::Selection(_))))
    }

    /// Substitute the captured values and report the first cursor position in graphemes.
    ///
    /// # Errors
    /// Returns fields with missing or invalid values in traversal order before evaluating dynamic values.
    pub fn expand(
        &self,
        context: &TextContext,
        arguments: &Arguments,
        blank: BlankArgument,
        dynamic: &impl DynamicValues,
    ) -> Result<Expansion, Vec<Argument>> {
        let missing = self.missing_arguments(arguments, blank);
        if !missing.is_empty() {
            return Err(missing);
        }

        let mut text = String::new();
        let mut cursor = None;
        for (source, token) in &self.parts {
            let (value, modifiers) = match token {
                Some(Token::Clipboard(offset, modifiers)) => (
                    context.clipboard.get(*offset).cloned().unwrap_or_default(),
                    modifiers,
                ),
                Some(Token::Selection(modifiers)) => (context.selection.clone(), modifiers),
                Some(Token::Date(date, modifiers)) => (dynamic.format_date(date), modifiers),
                Some(Token::Uuid(modifiers)) => (dynamic.uuid(), modifiers),
                Some(Token::Argument(argument, modifiers)) => (
                    supplied(arguments, &argument.name, blank)
                        .or(argument.default.as_deref())
                        .unwrap_or(source)
                        .to_owned(),
                    modifiers,
                ),
                Some(Token::Cursor) => {
                    cursor.get_or_insert(text.len());
                    continue;
                }
                Some(Token::Reference(_)) | None => {
                    text.push_str(source);
                    continue;
                }
            };
            text.push_str(&format_value(value, modifiers, self.encode));
        }
        let cursor = cursor.map(|byte| {
            text.grapheme_indices(true)
                .take_while(|&(start, _)| start < byte)
                .count()
        });
        Ok(Expansion { text, cursor })
    }
}

/// Text to deliver and its optional caret position after insertion.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Expansion {
    /// Expanded text.
    pub text: String,
    /// Grapheme count before the first cursor, or absent to use the end.
    pub cursor: Option<usize>,
}

fn supplied<'a>(values: &'a Arguments, name: &str, blank: BlankArgument) -> Option<&'a str> {
    let value = values.get(name)?.as_str();
    (blank == BlankArgument::Keep || !value.trim().is_empty()).then_some(value)
}

fn add_snippet<'a>(
    text: &'a str,
    references: &[Reference<'a>],
    stack: &mut Vec<&'a Path>,
    parts: &mut Vec<(&'a str, Option<Token>)>,
) {
    // The stack includes the root, leaving at most five nested snippets.
    const MAX_REFERENCES: usize = 5;
    for (source, token) in parse::tokens(text) {
        if let Some(Token::Reference(name)) = &token
            && stack.len() <= MAX_REFERENCES
            && let Some(target) = find_reference(name, references)
            && !stack.contains(&target.id)
        {
            stack.push(target.id);
            add_snippet(target.body, references, stack, parts);
            stack.pop();
        } else {
            parts.push((source, token));
        }
    }
}

fn find_reference<'a>(name: &str, references: &[Reference<'a>]) -> Option<Reference<'a>> {
    let name = fold(name);
    let matching = |reference: &&Reference<'_>| fold(reference.name) == name;
    references
        .iter()
        .filter(matching)
        .min_by_key(|reference| reference.id)
        .or_else(|| {
            references
                .iter()
                .filter(|reference| {
                    reference
                        .keyword
                        .is_some_and(|keyword| fold(keyword) == name)
                })
                .min_by_key(|reference| reference.id)
        })
        .copied()
}

#[derive(Debug)]
enum Token {
    Clipboard(usize, Vec<Modifier>),
    Selection(Vec<Modifier>),
    Date(DateRequest, Vec<Modifier>),
    Uuid(Vec<Modifier>),
    Argument(ArgumentValue, Vec<Modifier>),
    Reference(String),
    Cursor,
}

#[derive(Debug)]
struct ArgumentValue {
    name: String,
    default: Option<String>,
    options: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Modifier {
    Uppercase,
    Lowercase,
    Trim,
    Encode,
    Json,
    Raw,
}

impl Modifier {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "uppercase" => Some(Self::Uppercase),
            "lowercase" => Some(Self::Lowercase),
            "trim" => Some(Self::Trim),
            "percent-encode" => Some(Self::Encode),
            "json-stringify" => Some(Self::Json),
            "raw" => Some(Self::Raw),
            _ => None,
        }
    }
}

fn format_value(mut value: String, modifiers: &[Modifier], encode: bool) -> String {
    for modifier in modifiers {
        value = match modifier {
            Modifier::Uppercase => value.to_uppercase(),
            Modifier::Lowercase => value.to_lowercase(),
            Modifier::Trim => value.trim().to_owned(),
            Modifier::Encode => percent_encode(&value),
            Modifier::Json => json_string_contents(&value),
            Modifier::Raw => value,
        };
    }
    if encode
        && !modifiers
            .iter()
            .any(|modifier| matches!(modifier, Modifier::Raw | Modifier::Encode))
    {
        return percent_encode(&value);
    }
    value
}

fn percent_encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn json_string_contents(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            '\0'..='\u{1f}' => {
                let _ = write!(escaped, "\\u{:04x}", u32::from(ch));
            }
            ch => escaped.push(ch),
        }
    }
    escaped
}
