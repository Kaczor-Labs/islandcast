// Ported from Tinycast, Tinycast/Features/Snippets/Model/SnippetTemplateEngine.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::collections::BTreeMap;

use super::{ArgumentValue, DateField, DateOffset, DatePart, DateRequest, Modifier, Token};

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
        let after_open = &text[1..];
        let unquoted = outside_quotes(after_open).find(|(_, ch)| matches!(ch, '}' | '{'));
        let Some((end, brace)) = unquoted.or_else(|| {
            after_open
                .char_indices()
                .find(|(_, ch)| matches!(ch, '}' | '{'))
        }) else {
            return Some((std::mem::take(&mut text), None));
        };
        let end = end + 1;
        let (source, rest) = text.split_at(end + usize::from(brace == '}'));
        text = rest;
        let token = if unquoted.is_some() && brace == '}' {
            parse(&source[1..end])
        } else {
            None
        };
        Some((source, token))
    })
}

// Reports unquoted positions. Backslashes only escape characters within quotes.
fn outside_quotes(text: &str) -> impl Iterator<Item = (usize, char)> + '_ {
    let mut closing = None;
    let mut escaped = false;
    text.char_indices().filter(move |&(_, ch)| {
        if escaped {
            escaped = false;
        } else if let Some(end) = closing {
            if ch == '\\' {
                escaped = true;
            } else if ch == end {
                closing = None;
            }
        } else {
            closing = end_quote(ch);
            return closing.is_none();
        }
        false
    })
}

fn end_quote(ch: char) -> Option<char> {
    match ch {
        '"' => Some('"'),
        '“' => Some('”'),
        _ => None,
    }
}

fn parse(body: &str) -> Option<Token> {
    let mut parts = Vec::new();
    let mut start = 0;
    for (index, _) in outside_quotes(body).filter(|&(_, ch)| ch == '|') {
        parts.push(body[start..index].trim());
        start = index + 1;
    }
    parts.push(body[start..].trim());

    let (head, pipes) = parts.split_first()?;
    let modifiers: Vec<_> = pipes
        .iter()
        .map(|name| Modifier::parse(name))
        .collect::<Option<_>>()?;
    if let Some((prefix, name)) = head.split_once(':')
        && prefix.eq_ignore_ascii_case("snippet")
    {
        let name = name.trim();
        return (modifiers.is_empty() && !name.is_empty()).then(|| Token::Reference(name.into()));
    }
    let split = head.find(char::is_whitespace).unwrap_or(head.len());
    let command = head[..split].to_ascii_lowercase();
    let mut params = parameters(&head[split..])?;
    let mut take = |key| params.remove(key);
    let value = match command.as_str() {
        "clipboard" => Token::Clipboard(
            take("offset").map_or(Some(0), |value| value.parse().ok())?,
            modifiers,
        ),
        "selection" | "selectedtext" => Token::Selection(modifiers),
        "uuid" => Token::Uuid(modifiers),
        "cursor" if modifiers.is_empty() => Token::Cursor,
        "snippet" if modifiers.is_empty() => {
            let name = take("name")?;
            (!name.trim().is_empty()).then(|| Token::Reference(name.trim().into()))?
        }
        "argument" | "query" => {
            let name = take("name")
                .unwrap_or_else(|| "Argument".into())
                .trim()
                .to_owned();
            if name.is_empty() {
                return None;
            }
            let default = take("default");
            let options = if let Some(value) = take("options") {
                let options: Vec<_> = value
                    .split(',')
                    .map(str::trim)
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

fn parameter(text: &str) -> Option<(&str, &str)> {
    let name_end = text
        .find(|ch: char| ch.is_whitespace() || ch == '=')
        .unwrap_or(text.len());
    let name = &text[..name_end];
    if name.is_empty() || !name.chars().all(|ch| ch.is_ascii_alphabetic()) {
        return None;
    }
    let rest = text[name_end..].trim_start().strip_prefix('=')?;
    Some((name, rest.trim_start()))
}

fn parameters(mut text: &str) -> Option<BTreeMap<&str, String>> {
    let mut params = BTreeMap::new();
    while !text.trim().is_empty() {
        let (key, rest) = parameter(text.trim_start())?;
        let (value, remaining) = if let Some(end) = rest.chars().next().and_then(end_quote) {
            let (value, remaining) = quoted(&rest[rest.chars().next()?.len_utf8()..], end)?;
            if remaining.starts_with(|ch: char| !ch.is_whitespace()) {
                return None;
            }
            (value, remaining)
        } else {
            let boundary = rest
                .match_indices(char::is_whitespace)
                .find(|&(index, _)| parameter(rest[index..].trim_start()).is_some())
                .map_or(rest.len(), |(index, _)| index);
            let value = rest[..boundary].trim_end();
            if value.is_empty() || value.contains(['"', '“', '”']) {
                return None;
            }
            (value.to_owned(), &rest[boundary..])
        };
        if params.insert(key, value).is_some() {
            return None;
        }
        text = remaining;
    }
    Some(params)
}

fn quoted(text: &str, end: char) -> Option<(String, &str)> {
    let mut value = String::new();
    let mut chars = text.char_indices();
    while let Some((index, ch)) = chars.next() {
        match ch {
            ch if ch == end => return Some((value, &text[index + ch.len_utf8()..])),
            '\\' => value.push(match chars.next()?.1 {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                ch if ch == end || matches!(ch, '"' | '\\') => ch,
                _ => return None,
            }),
            ch => value.push(ch),
        }
    }
    None
}
