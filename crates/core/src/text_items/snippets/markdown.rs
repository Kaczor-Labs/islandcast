// Ported from Tinycast, Tinycast/Features/Snippets/Model/SnippetMarkdownSerializer.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;

use super::{Draft, Error};

const DELIMITER: &str = "---";

pub(super) fn parse(text: &str, path: &Path) -> Result<Draft, Error> {
    let (first, rest) = line(text);
    // Foundation's `capitalized`: hyphens become spaces, and each whitespace-separated word gets
    // an uppercase first character and lowercase rest.
    let default_name = || {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let mut word_start = true;
        let mut name = String::with_capacity(stem.len());
        for ch in stem.chars().map(|ch| if ch == '-' { ' ' } else { ch }) {
            if word_start {
                name.extend(ch.to_uppercase());
            } else {
                name.extend(ch.to_lowercase());
            }
            word_start = ch.is_whitespace();
        }
        name
    };
    let mut draft = Draft {
        name: default_name(),
        ..Draft::default()
    };
    if first != DELIMITER {
        draft.body = text.to_owned();
        return Ok(draft);
    }

    let mut tail = rest;
    let mut seen = BTreeSet::new();
    let mut number = 1;
    while !tail.is_empty() {
        number += 1;
        let (entry, rest) = line(tail);
        tail = rest;
        if entry == DELIMITER {
            draft.body = tail.to_owned();
            return Ok(draft);
        }
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let invalid = |reason| Error::Frontmatter {
            line: number,
            reason,
        };
        let (key, value) = entry
            .split_once(':')
            .ok_or_else(|| invalid("expected a key and value"))?;
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        if !seen.insert(key.clone()) {
            return Err(invalid("duplicate frontmatter key"));
        }
        let string = || decode_string(value).ok_or_else(|| invalid("invalid double-quoted string"));
        let flag = || match value {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(invalid("expected true or false")),
        };
        match key.as_str() {
            "name" => {
                let name = string()?;
                if !name.trim().is_empty() {
                    draft.name = name;
                }
            }
            "keyword" => draft.keyword = Some(string()?),
            "enabled" => draft.enabled = flag()?,
            "show_confirmation" => draft.confirm = flag()?,
            "pinned" => draft.pinned = flag()?,
            _ => return Err(invalid("unsupported frontmatter key")),
        }
    }

    Err(Error::Frontmatter {
        line: 1,
        reason: "missing closing frontmatter delimiter",
    })
}

pub(super) fn format(draft: &Draft) -> String {
    let mut out = format!("{DELIMITER}\nname: ");
    append_string(&mut out, &draft.name);
    out.push('\n');
    if let Some(keyword) = &draft.keyword {
        out.push_str("keyword: ");
        append_string(&mut out, keyword);
        out.push('\n');
    }
    let _ = write!(
        out,
        "enabled: {}\nshow_confirmation: {}\n",
        draft.enabled, draft.confirm
    );
    if draft.pinned {
        out.push_str("pinned: true\n");
    }
    let _ = write!(out, "{DELIMITER}\n{}", draft.body);
    out
}

fn decode_string(value: &str) -> Option<String> {
    let mut input = value.strip_prefix('"')?.chars();
    let mut decoded = String::new();
    while let Some(ch) = input.next() {
        match ch {
            '"' => {
                return input
                    .as_str()
                    .trim_matches([' ', '\t'])
                    .is_empty()
                    .then_some(decoded);
            }
            '\\' => decoded.push(match input.next()? {
                ch @ ('"' | '\\') => ch,
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                _ => return None,
            }),
            '\t' | '\r' | '\n' => return None,
            ch => decoded.push(ch),
        }
    }
    None
}

fn append_string(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch => out.push(ch),
        }
    }
    out.push('"');
}

fn line(text: &str) -> (&str, &str) {
    let Some(end) = text.find(['\n', '\r']) else {
        return (text, "");
    };
    let tail = &text[end..];
    let newline_len = if tail.starts_with("\r\n") { 2 } else { 1 };
    (&text[..end], &tail[newline_len..])
}

pub(super) fn nonempty(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}
