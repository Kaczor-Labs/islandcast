// Ported from Tinycast, Tinycast/Features/Snippets/Model/SnippetTemplateEngine.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::collections::BTreeMap;

use super::{ArgumentValue, DateField, DateOffset, DatePart, DateRequest, Modifier, Token};

// A token runs from `{` to the first `}`, as in the source: a malformed one leaves its `{` as text
// and parsing resumes right after it, so `{"a":"{date}"}` still expands the inner date.
pub(super) fn tokens(mut text: &str) -> impl Iterator<Item = (&str, Option<Token>)> {
    std::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let Some(start) = text.find('{') else {
            return Some((std::mem::take(&mut text), None));
        };
        if start > 0 {
            let (literal, rest) = text.split_at(start);
            text = rest;
            return Some((literal, None));
        }
        let Some(close) = text.find('}') else {
            return Some((std::mem::take(&mut text), None));
        };
        let token = parse(&text[1..close]);
        let (source, rest) = text.split_at(if token.is_some() { close + 1 } else { 1 });
        text = rest;
        Some((source, token))
    })
}

fn end_quote(ch: char) -> Option<char> {
    match ch {
        '"' => Some('"'),
        '“' => Some('”'),
        _ => None,
    }
}

// Swift's `.whitespaces`: tabs and spaces, not line breaks.
fn trim(text: &str) -> &str {
    text.trim_matches(|ch: char| {
        ch.is_whitespace()
            && !matches!(
                ch,
                '\n' | '\u{b}' | '\u{c}' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}'
            )
    })
}

// Splits on pipes outside a quoted value; an unclosed quote or an empty part is malformed.
fn split_on_pipes(body: &str) -> Option<Vec<&str>> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut closing = None;
    let mut escaped = false;
    for (index, ch) in body.char_indices() {
        if escaped {
            escaped = false;
        } else if let Some(end) = closing {
            if ch == '\\' {
                escaped = true;
            } else if ch == end {
                closing = None;
            }
        } else if ch == '|' {
            parts.push(trim(&body[start..index]));
            start = index + 1;
        } else {
            closing = end_quote(ch);
        }
    }
    if closing.is_some() {
        return None;
    }
    parts.push(trim(&body[start..]));
    parts.iter().all(|part| !part.is_empty()).then_some(parts)
}

fn parse(body: &str) -> Option<Token> {
    let parts = split_on_pipes(body)?;
    let (head, pipes) = parts.split_first()?;
    let modifiers: Vec<_> = pipes
        .iter()
        .map(|name| Modifier::parse(name))
        .collect::<Option<_>>()?;
    // Structural tokens are spelled exactly; they produce no text, so a modifier is malformed.
    if *head == "cursor" {
        return modifiers.is_empty().then_some(Token::Cursor);
    }
    if let Some(name) = head.strip_prefix("snippet:") {
        let name = trim(name);
        return (modifiers.is_empty() && !name.is_empty()).then(|| Token::Reference(name.into()));
    }
    let (command, mut params) = parse_token(head)?;
    let mut take = |key| params.remove(key);
    let value = match command.as_str() {
        "clipboard" => Token::Clipboard(
            take("offset").map_or(Some(0), |value| value.parse().ok())?,
            modifiers,
        ),
        "selection" | "selectedtext" => Token::Selection(modifiers),
        "uuid" => Token::Uuid(modifiers),
        "snippet" if modifiers.is_empty() => {
            let name = take("name")?;
            let name = trim(&name);
            (!name.is_empty()).then(|| Token::Reference(name.into()))?
        }
        "argument" | "query" => {
            let name = trim(&take("name").unwrap_or_else(|| "Argument".into())).to_owned();
            if name.is_empty() {
                return None;
            }
            let default = take("default");
            let options = if let Some(value) = take("options") {
                let options: Vec<_> = value
                    .split(',')
                    .map(trim)
                    .filter(|choice| !choice.is_empty())
                    .map(str::to_owned)
                    .collect();
                if options.is_empty() {
                    return None;
                }
                options
            } else {
                Vec::new()
            };
            Token::Argument(
                ArgumentValue {
                    name,
                    default,
                    options,
                },
                modifiers,
            )
        }
        "date" | "time" | "datetime" | "day" => {
            let part = match command.as_str() {
                "date" => DatePart::Date,
                "time" => DatePart::Time,
                "datetime" => DatePart::DateTime,
                _ => DatePart::Weekday,
            };
            let format = take("format");
            let locale = take("locale");
            if format.as_deref() == Some("")
                || locale.as_deref() == Some("")
                || (format.is_some() && locale.is_some())
            {
                return None;
            }
            let offsets = take("offset").map_or_else(
                || Some(Vec::new()),
                |value| {
                    let mut offsets = value.split_whitespace().peekable();
                    offsets.peek()?;
                    offsets.map(parse_offset).collect()
                },
            )?;
            Token::Date(
                DateRequest {
                    part,
                    format,
                    locale,
                    offsets,
                },
                modifiers,
            )
        }
        _ => return None,
    };
    params.is_empty().then_some(value)
}

fn parse_offset(text: &str) -> Option<DateOffset> {
    let (number, unit) = text.split_at(text.char_indices().last()?.0);
    let field = match unit {
        "m" => DateField::Minute,
        "h" => DateField::Hour,
        "d" => DateField::Day,
        "M" => DateField::Month,
        "y" => DateField::Year,
        _ => return None,
    };
    Some(DateOffset {
        amount: number.parse().ok()?,
        field,
    })
}

fn key_end(text: &str) -> usize {
    text.find(|ch: char| ch.is_whitespace() || ch == '=')
        .unwrap_or(text.len())
}

// `date offset="+1d"` → the command and its parameters; values may be quoted or bare.
fn parse_token(head: &str) -> Option<(String, BTreeMap<&str, String>)> {
    let head = head.trim_start();
    let end = key_end(head);
    if end == 0 {
        return None;
    }
    let command = head[..end].to_lowercase();
    let mut rest = &head[end..];
    let mut params = BTreeMap::new();
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            return Some((command, params));
        }
        let end = key_end(rest);
        if end == 0 {
            return None;
        }
        let key = &rest[..end];
        rest = rest[end..].trim_start().strip_prefix('=')?.trim_start();
        let value;
        if let Some(close) = rest.chars().next().and_then(end_quote) {
            (value, rest) = quoted(&rest[rest.chars().next()?.len_utf8()..], close)?;
        } else {
            let bare;
            (bare, rest) = bare_value(rest)?;
            value = bare.to_owned();
        }
        if params.insert(key, value).is_some() {
            return None;
        }
    }
}

// Runs to the next `key=`, so an unquoted `format=MMM d, yyyy` keeps its spaces. Each whitespace
// run is crossed once.
fn bare_value(text: &str) -> Option<(&str, &str)> {
    let mut end = 0;
    let mut index = 0;
    while let Some(ch) = text[index..].chars().next() {
        if ch.is_whitespace() {
            let after = text[index..].trim_start();
            index = text.len() - after.len();
            let key = key_end(after);
            if key > 0 && after[key..].trim_start().starts_with('=') {
                break;
            }
        } else {
            index += ch.len_utf8();
            end = index;
        }
    }
    (end > 0).then(|| text.split_at(end))
}

fn quoted(text: &str, end: char) -> Option<(String, &str)> {
    let mut value = String::new();
    let mut chars = text.char_indices();
    while let Some((index, ch)) = chars.next() {
        match ch {
            '\\' => value.push(match chars.next()?.1 {
                '\\' => '\\',
                '"' => '"',
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                _ => return None,
            }),
            ch if ch == end => return Some((value, &text[index + ch.len_utf8()..])),
            ch => value.push(ch),
        }
    }
    None
}
