//! Reads one top-level value out of `defaults export <domain> -`.

use super::{BackendError, Value};

/// The value under `key` in an exported XML property list, `None` when the key is absent.
///
/// # Errors
/// [`BackendError::Unsupported`] for a dictionary, array, date or data value, and
/// [`BackendError::Failed`] when the text is not a property list.
pub fn export_value(xml: &str, key: &str) -> Result<Option<Value>, BackendError> {
    let start = xml.find("<plist").ok_or_else(unreadable)?;
    let mut tags = Tags(&xml[start..]);
    tags.open("plist")?;
    let dict = tags.next()?;
    if dict.name != "dict" || dict.closing {
        return Err(unreadable());
    }
    if dict.empty {
        return Ok(None);
    }
    loop {
        let tag = tags.next()?;
        if tag.closing && tag.name == "dict" {
            return Ok(None);
        }
        if tag.name != "key" || tag.closing {
            return Err(unreadable());
        }
        let name = if tag.empty {
            String::new()
        } else {
            tags.text("key")?
        };
        let value = tags.value()?;
        if name == key {
            return value.map(Some);
        }
    }
}

fn unreadable() -> BackendError {
    BackendError::Failed("defaults export returned an unreadable property list".to_owned())
}

struct Tag<'xml> {
    name: &'xml str,
    closing: bool,
    empty: bool,
}

struct Tags<'xml>(&'xml str);

impl<'xml> Tags<'xml> {
    /// The next element tag, past declarations and comments.
    fn next(&mut self) -> Result<Tag<'xml>, BackendError> {
        loop {
            let open = self.0.find('<').ok_or_else(unreadable)?;
            let close = self.0[open..].find('>').ok_or_else(unreadable)? + open;
            let inner = &self.0[open + 1..close];
            self.0 = &self.0[close + 1..];
            if inner.starts_with(['?', '!']) {
                continue;
            }
            let closing = inner.starts_with('/');
            let empty = inner.ends_with('/');
            let name = inner
                .trim_start_matches('/')
                .trim_end_matches('/')
                .split_whitespace()
                .next()
                .ok_or_else(unreadable)?;
            return Ok(Tag {
                name,
                closing,
                empty,
            });
        }
    }

    fn open(&mut self, name: &str) -> Result<(), BackendError> {
        let tag = self.next()?;
        if tag.name == name && !tag.closing && !tag.empty {
            Ok(())
        } else {
            Err(unreadable())
        }
    }

    /// The decoded text up to `</name>`.
    fn text(&mut self, name: &str) -> Result<String, BackendError> {
        let end = format!("</{name}>");
        let at = self.0.find(&end).ok_or_else(unreadable)?;
        let text = html_escape::decode_html_entities(&self.0[..at]).into_owned();
        self.0 = &self.0[at + end.len()..];
        Ok(text)
    }

    /// The next value; the inner result is `Unsupported` for a type that can't be restored.
    fn value(&mut self) -> Result<Result<Value, BackendError>, BackendError> {
        let tag = self.next()?;
        if tag.closing {
            return Err(unreadable());
        }
        let text = |tags: &mut Self| {
            if tag.empty {
                Ok(String::new())
            } else {
                tags.text(tag.name)
            }
        };
        Ok(Ok(match tag.name {
            "true" | "false" if tag.empty => Value::Bool(tag.name == "true"),
            "integer" => Value::Integer(text(self)?.trim().parse().map_err(|_| unreadable())?),
            "real" => Value::Real(text(self)?.trim().parse().map_err(|_| unreadable())?),
            "string" => Value::String(text(self)?),
            "data" | "date" => {
                text(self)?;
                return Ok(Err(BackendError::Unsupported));
            }
            "dict" | "array" => {
                if !tag.empty {
                    self.skip_container()?;
                }
                return Ok(Err(BackendError::Unsupported));
            }
            _ => return Err(unreadable()),
        }))
    }

    /// Moves past the end of the dictionary or array just opened. Text can't hold `<`, so
    /// counting container tags is enough.
    fn skip_container(&mut self) -> Result<(), BackendError> {
        let mut depth = 1_usize;
        while depth > 0 {
            let tag = self.next()?;
            if matches!(tag.name, "dict" | "array") && !tag.empty {
                if tag.closing {
                    depth -= 1;
                } else {
                    depth += 1;
                }
            }
        }
        Ok(())
    }
}
